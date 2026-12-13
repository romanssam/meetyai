use super::*;
use crate::codex::transport;
use crate::meetings::Chat;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use tauri::Manager;

async fn worker<T: Send + 'static>(run: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(run)
        .await
        .map_err(|_| "Не удалось проверить настройки.")?
}

#[tauri::command]
pub(crate) fn get_settings() -> Result<Settings> {
    load(&database()?)
}

#[tauri::command]
pub(crate) async fn check_codex() -> Result<transport::Account> {
    worker(|| inspect_codex(&database()?)).await
}

fn inspect_codex(db: &KnowledgeBase) -> Result<transport::Account> {
    let info = transport::Server::inspect();
    let profiles = info
        .as_ref()
        .ok()
        .map(|account| account.servers.as_slice())
        .unwrap_or_default();
    refresh_registrations(
        db,
        profiles,
        info.as_ref().is_ok_and(|account| account.signed_in),
    )?;
    info
}

fn refresh_registrations(db: &KnowledgeBase, profiles: &[Server], signed_in: bool) -> Result<()> {
    for saved in load(db)?.servers.iter().filter(|s| s.kind == "codex") {
        if !signed_in
            || !profiles
                .iter()
                .any(|p| p.key == saved.key && p.fingerprint == saved.fingerprint)
        {
            revoke(saved)?;
        }
    }
    for profile in profiles {
        remember(profile.receipt())?;
    }
    apply_permissions(db)
}

fn login_command() -> std::process::Command {
    use std::process::Stdio;
    let mut command = transport::codex_command(false);
    command
        .arg("login")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[tauri::command]
pub(crate) fn login_codex() -> Result<()> {
    let mut child = login_command()
        .spawn()
        .map_err(|_| "Не удалось открыть вход. Проверьте установку Codex.")?;
    codex::transport::clear();
    std::thread::spawn(move || {
        let _ = child.wait();
        codex::transport::clear();
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn inspect_agent(
    mut agent: Agent,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Agent> {
    worker(move || {
        if agent.kind == "claude" && agent.path.trim().is_empty() {
            let home = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".local/bin"));
            let path = std::env::var_os("PATH").unwrap_or_default();
            let exe = home
                .into_iter()
                .chain(std::env::split_paths(&path))
                .filter(|p| p.is_absolute())
                .map(|p| p.join("claude.exe"))
                .find(|p| p.is_file())
                .ok_or("Claude Code не найден. Укажите путь к установленному claude.exe.")?;
            agent.path = exe.to_string_lossy().into_owned();
        }
        agent.validate()?;
        validate_inputs(
            &database()?,
            agent.inputs(),
            origin,
            confirmed_values.as_deref().unwrap_or_default(),
        )?;
        agent.fingerprint = program::fingerprint(&agent.kind, &agent.path, &agent.args)?;
        Ok(agent)
    })
    .await
}

#[tauri::command]
pub(crate) async fn check_agent(
    agent: Agent,
    trusted: bool,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Agent> {
    worker(move || {
        if !trusted {
            return Err("Подтвердите доверие к программе.".into());
        }
        validate_inputs(
            &database()?,
            agent.inputs(),
            origin,
            confirmed_values.as_deref().unwrap_or_default(),
        )?;
        agent.verify()?;
        program::check(&agent)?;
        remember(digest(&agent))?;
        Ok(agent)
    })
    .await
}

#[tauri::command]
pub(crate) async fn inspect_mcp(
    mut server: Server,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Server> {
    worker(move || {
        if server.kind != "stdio" {
            return Err(INVALID.into());
        }
        server.validate()?;
        validate_inputs(
            &database()?,
            server.inputs(),
            origin,
            confirmed_values.as_deref().unwrap_or_default(),
        )?;
        server.fingerprint = mcp::fingerprint(&server)?;
        Ok(server)
    })
    .await
}

#[tauri::command]
pub(crate) async fn check_mcp(
    mut server: Server,
    trusted: bool,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Server> {
    worker(move || {
        if server.kind != "codex" && !trusted {
            return Err("Подтвердите доверие к серверу.".into());
        }
        if server.kind == "codex" && server.fingerprint.is_empty() {
            return Err(CHANGED.into());
        }
        let db = database()?;
        server.validate()?;
        validate_inputs(
            &db,
            server.inputs(),
            origin,
            confirmed_values.as_deref().unwrap_or_default(),
        )?;
        let old = load(&db)?;
        if let Some(prev) = old.servers.iter().find(|s| s.key == server.key) {
            revoke(prev)?;
        }
        if server.kind != "codex" {
            if inspect_codex(&db).is_ok_and(|info| {
                info.servers
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&server.name))
            }) {
                return Err("Имя уже используется сервером Codex.".into());
            }
            let fingerprint = mcp::fingerprint(&server)?;
            if server.kind == "stdio" && server.fingerprint != fingerprint {
                return Err(CHANGED.into());
            }
            server.fingerprint = fingerprint;
        }
        server.reserve_secret(&old)?;
        let checked = Connection::check(&server, &AtomicBool::new(false));
        if let Some(previous) = old.servers.iter().find(|s| s.key == server.key) {
            let grants = if previous.enabled
                && checked
                    .as_ref()
                    .is_ok_and(|c| c.receipt() == previous.receipt())
            {
                previous
                    .allowed_tools
                    .iter()
                    .map(|name| previous.grant(name))
                    .collect::<Result<Vec<_>>>()?
            } else {
                vec![]
            };
            mark_verified(&server.key, grants)?;
        }
        checked
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_settings(
    app: tauri::AppHandle,
    mut settings: Settings,
    origin: Option<i64>,
    confirmed_values: Option<Vec<String>>,
) -> Result<Settings> {
    worker(move || {
        let db = database()?;
        let old = load(&db)?;
        settings.validate()?;
        settings.validate_edits(
            &db,
            &old,
            origin,
            confirmed_values.as_deref().unwrap_or_default(),
        )?;
        if settings.codex != old.codex {
            inspect_codex(&db)?.choose(&settings.codex)?;
        }
        let chat = app.state::<Chat>();
        {
            let _guard = chat.idle()?;
            if app.state::<crate::Sessions>().busy() {
                return Err(BUSY.into());
            }
            for previous in old.servers.iter().filter(|s| s.kind == "codex") {
                if !settings.servers.iter().any(|s| s.key == previous.key) {
                    settings.servers.push(Server {
                        enabled: false,
                        allowed_tools: Vec::new(),
                        ..previous.clone()
                    });
                }
            }
            settings.save(&db, &old)?;
        }
        if old.codex != settings.codex || old.active_agent != settings.active_agent {
            transport::clear();
            codex::warm_up();
        }
        Ok(settings)
    })
    .await
}

pub(crate) fn restore_permissions() {
    std::thread::spawn(|| {
        let Ok(db) = database() else { return };
        let Ok(settings) = load(&db) else { return };
        for server in settings
            .servers
            .iter()
            .filter(|s| s.enabled && s.kind == "codex")
        {
            let _ = Connection::verified(&db, server, &AtomicBool::new(false));
        }
    });
}

pub(crate) fn default_handbook(
    db: &KnowledgeBase,
    settings: &mut Settings,
    cancel: &AtomicBool,
) -> Result<()> {
    if settings.servers.iter().any(Server::handbook) {
        return Ok(());
    }
    let source = Server {
        key: "codex-project_handbook".into(),
        kind: "codex".into(),
        name: codex::SERVER.into(),
        ..Default::default()
    };
    let mut server = Connection::check(&source, cancel)?;
    server.enabled = true;
    server.allowed_tools = vec![codex::TOOL.into()];
    let before = settings.clone();
    settings.servers.push(server);
    settings.save(db, &before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn login_only_forwards_the_codex_environment() {
        let cmd = login_command();
        let names: Vec<_> = cmd
            .get_envs()
            .filter_map(|(key, value)| value.map(|_| key.to_string_lossy().to_ascii_uppercase()))
            .collect();
        assert!(names.iter().any(|k| k == "PATH"));
        assert!(
            !names
                .iter()
                .any(|k| k.starts_with("MEETYAI_MCP_") || k == "HANDBOOK_AGENT_TOKEN")
        );
        assert!(cmd.get_args().eq(["login"]));
    }

    fn profile() -> Server {
        Server {
            key: "codex-project_handbook".into(),
            kind: "codex".into(),
            name: codex::SERVER.into(),
            fingerprint: "snapshot".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_disabled_discovered_profile_prevents_automatic_handbook_after_restart() {
        let _serial = PERMISSIONS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let db = KnowledgeBase::open(&path, "qa").unwrap();
        let source = profile();
        refresh_registrations(&db, std::slice::from_ref(&source), true).unwrap();
        let mut settings = Settings {
            servers: vec![source],
            ..Default::default()
        };
        settings.save(&db, &Settings::default()).unwrap();
        drop(db);
        let db = KnowledgeBase::open(path, "qa").unwrap();
        let mut settings = load(&db).unwrap();
        assert!(settings.servers.iter().any(Server::handbook));
        default_handbook(&db, &mut settings, &AtomicBool::new(true)).unwrap();
        assert!(settings.servers[0].grant(codex::TOOL).is_err());
        assert_eq!(settings.revision, 1);
    }

    #[test]
    fn a_changed_or_absent_profile_hides_old_messages_and_sources_without_restart() {
        let _serial = PERMISSIONS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut db = KnowledgeBase::open(&path, "qa").unwrap();
        let original = profile();
        let source = Server {
            enabled: true,
            tools: vec![Tool {
                name: codex::TOOL.into(),
                input_schema: json!({"type":"object","properties":{}}),
            }],
            allowed_tools: vec![codex::TOOL.into()],
            ..original.clone()
        };
        remember(source.receipt()).unwrap();
        let mut settings = Settings {
            servers: vec![source],
            ..Default::default()
        };
        settings.save(&db, &Settings::default()).unwrap();
        let grant = settings.servers[0].grant(codex::TOOL).unwrap();
        let key = db.create_meeting("Test", None).unwrap();
        let message = db
            .begin_question(&key, "Question", None, None, None, false)
            .unwrap();
        db.bind_attempt(
            &key,
            message,
            &meetyai::knowledge::Attempt {
                agent: "qa".into(),
                fingerprint: "qa".into(),
                model: None,
                effort: None,
                summary: None,
                manual: true,
                tool: Some(grant.clone()),
            },
        )
        .unwrap();
        let id = db
            .record_tool_excerpt(&key, message, &grant, "Test", "Sample")
            .unwrap();
        db.cite(&key, message, &[(1, id)]).unwrap();
        db.append_delta(&key, message, "Result").unwrap();
        db.finish_turn(&key, message, "completed", None).unwrap();
        refresh_registrations(&db, std::slice::from_ref(&original), true).unwrap();
        assert!(db.open_evidence(&key, id).is_ok());
        for (profiles, signed_in) in [
            (vec![original.clone()], false),
            (
                vec![Server {
                    fingerprint: "changed".into(),
                    ..original
                }],
                true,
            ),
            (vec![], true),
        ] {
            mark_verified(&grant.server_key, vec![grant.clone()]).unwrap();
            apply_permissions(&db).unwrap();
            assert!(db.open_evidence(&key, id).is_ok());
            refresh_registrations(&db, &profiles, signed_in).unwrap();
            assert!(db.open_evidence(&key, id).is_err());
            let other = KnowledgeBase::open(&path, "qa").unwrap();
            apply_permissions(&other).unwrap();
            assert_eq!(
                other.messages(&key).unwrap().last().unwrap().status,
                "restricted"
            );
        }
    }
}
