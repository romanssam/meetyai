mod catalog;
mod commands;
pub(crate) use catalog::{Connection, ToolInput, read_tools};
pub(crate) use commands::*;

use crate::{
    codex::{self, safety},
    mcp,
    meetings::{database, db_error},
    program,
};
use meetyai::knowledge::{KnowledgeBase, ToolGrant};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

type Result<T> = std::result::Result<T, String>;
const CHANGED: &str =
    "Подключение изменилось. Проверьте его в настройках и отправьте новый вопрос.";
const INVALID: &str = "Проверьте значения в настройках.";
const DENIED: &str =
    "Нет доступа к выбранному инструменту. Проверьте сервер и разрешения в настройках.";
const BUSY: &str = "Остановите запись и дождитесь завершения ответа перед изменением настроек.";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Agent {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub path: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Tool {
    pub name: String,
    pub input_schema: Value,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(crate) struct Server {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub path: String,
    pub args: Vec<String>,
    pub url: String,
    pub secret_env: String,
    pub environment_id: Option<String>,
    pub enabled: bool,
    pub allowed_tools: Vec<String>,
    pub fingerprint: String,
    pub version: String,
    pub tools: Vec<Tool>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Codex {
    pub model: String,
    pub effort: String,
    pub summary: String,
}

impl Default for Codex {
    fn default() -> Self {
        Self {
            model: String::new(),
            effort: "low".into(),
            summary: "auto".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Audio {
    output: String,
    input: String,
    microphone_enabled: bool,
    save_audio: bool,
    save_transcript: bool,
    lookback: u32,
    model: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Settings {
    pub revision: i64,
    pub codex: Codex,
    pub active_agent: String,
    pub agents: Vec<Agent>,
    pub servers: Vec<Server>,
    audio: Audio,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 0,
            codex: Codex::default(),
            active_agent: "codex".into(),
            agents: Vec::new(),
            servers: Vec::new(),
            audio: Audio {
                lookback: 20,
                ..Audio::default()
            },
        }
    }
}

pub(crate) fn digest(data: impl Serialize) -> String {
    Sha256::digest(serde_json::to_vec(&data).expect("serializable configuration"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && safety::check(s).is_ok()
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 160
        && !name.chars().any(char::is_control)
        && safety::check(name).is_ok()
}

fn validate_strings(
    db: &KnowledgeBase,
    value: &Value,
    origin: Option<i64>,
    confirmed: &[String],
) -> Result<()> {
    fn collect<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) => out.push(s),
            Value::Array(a) => {
                for item in a {
                    collect(item, out)
                }
            }
            Value::Object(map) => {
                for (k, item) in map {
                    out.push(k);
                    collect(item, out)
                }
            }
            _ => {}
        }
    }
    let mut strings = Vec::new();
    collect(value, &mut strings);
    validate_inputs(db, strings, origin, confirmed)
}

fn validate_inputs(
    db: &KnowledgeBase,
    mut strings: Vec<&str>,
    origin: Option<i64>,
    confirmed: &[String],
) -> Result<()> {
    if strings.len() > 6000 || strings.iter().any(|s| s.len() > 8192 || s.contains('\0')) {
        return Err(INVALID.into());
    }
    let mut unique = HashSet::new();
    strings.retain(|s| !s.is_empty() && unique.insert(*s));
    strings.retain(|s| !confirmed.iter().any(|value| value == s));
    db.validate_shared(&strings, origin, false)
        .map_err(db_error)
}

fn local_fields(key: &str, name: &str, path: &str, args: &[String]) -> Result<()> {
    if !identifier(key)
        || key == "codex"
        || key.starts_with("codex-")
        || !valid_name(name)
        || args.len() > 64
        || path.len() > 2048
    {
        return Err(INVALID.into());
    }
    for s in args.iter().map(String::as_str).chain([path]) {
        safety::check(s)?;
        if s.len() > 2048 || s.chars().any(char::is_control) {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

impl Agent {
    fn inputs(&self) -> Vec<&str> {
        let mut fields = vec![self.name.as_str(), self.path.as_str()];
        fields.extend(self.args.iter().map(String::as_str));
        fields
    }

    pub fn verify(&self) -> Result<()> {
        self.validate()?;
        if self.fingerprint != program::fingerprint(&self.kind, &self.path, &self.args)? {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        local_fields(&self.key, &self.name, &self.path, &self.args)?;
        if !matches!(self.kind.as_str(), "cli" | "claude")
            || self.kind == "claude" && !self.args.is_empty()
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

impl Server {
    fn inputs(&self) -> Vec<&str> {
        if self.kind == "codex" {
            return Vec::new();
        }
        let mut fields = vec![
            self.name.as_str(),
            self.path.as_str(),
            self.url.as_str(),
            self.secret_env.as_str(),
        ];
        fields.extend(self.args.iter().map(String::as_str));
        fields
    }

    fn check_name(&self, servers: &[Server]) -> Result<()> {
        if servers.iter().any(|other| {
            (self.kind == "codex") != (other.kind == "codex")
                && self.name.eq_ignore_ascii_case(&other.name)
        }) {
            return Err("Имя уже используется другим сервером MCP.".into());
        }
        Ok(())
    }

    fn reserve_secret(&self, settings: &Settings) -> Result<()> {
        if self.secret_env.is_empty() {
            return Ok(());
        }
        const CONFLICT: &str = "Для этого подключения выберите отдельную переменную окружения.";
        let destination =
            |s: &Server| digest((&s.key, &s.kind, &s.url, &s.path, &s.args, &s.fingerprint));
        let current = destination(self);
        if settings
            .servers
            .iter()
            .any(|s| s.secret_env == self.secret_env && destination(s) != current)
        {
            return Err(CONFLICT.into());
        }
        static RESERVATIONS: LazyLock<Mutex<std::collections::HashMap<String, String>>> =
            LazyLock::new(Default::default);
        let mut reserved = RESERVATIONS.lock().map_err(|_| CHANGED)?;
        if reserved
            .get(&self.secret_env)
            .is_some_and(|owner| *owner != current)
        {
            return Err(CONFLICT.into());
        }
        reserved.insert(self.secret_env.clone(), current);
        Ok(())
    }

    pub fn handbook(&self) -> bool {
        self.kind == "codex" && self.name == codex::SERVER
    }
    fn validate(&self) -> Result<()> {
        if !identifier(&self.name)
            || !identifier(&self.key)
            || self.tools.len() > 300
            || self.allowed_tools.len() > 300
        {
            return Err(INVALID.into());
        }
        match self.kind.as_str() {
            "codex"
                if self.key.starts_with("codex-")
                    && self.url.is_empty()
                    && self.path.is_empty()
                    && self.args.is_empty()
                    && self.secret_env.is_empty() => {}
            "stdio" | "https" => {
                local_fields(&self.key, &self.name, &self.path, &self.args)?;
                if self.environment_id.is_some()
                    || matches!(
                        self.name.to_ascii_lowercase().as_str(),
                        "project_handbook" | "meetyai" | "codex" | "search_knowledge"
                    )
                {
                    return Err(INVALID.into());
                }
                safety::check(&self.url)?;
                if self.kind == "https" && (!self.path.is_empty() || !self.args.is_empty())
                    || self.kind == "stdio" && !self.url.is_empty()
                {
                    return Err(INVALID.into());
                }
            }
            _ => return Err(INVALID.into()),
        }
        if self
            .allowed_tools
            .iter()
            .any(|t| !identifier(t) || !self.tools.iter().any(|item| &item.name == t))
        {
            return Err(DENIED.into());
        }
        Ok(())
    }

    fn receipt(&self) -> String {
        digest((
            &self.kind,
            &self.name,
            &self.key,
            &self.environment_id,
            &self.fingerprint,
            &self.path,
            &self.url,
            &self.args,
            &self.secret_env,
            &self.tools,
        ))
    }

    pub fn grant(&self, tool: &str) -> Result<ToolGrant> {
        if !self.enabled || self.version.is_empty() || !self.allowed_tools.iter().any(|t| t == tool)
        {
            return Err(DENIED.into());
        }
        Ok(ToolGrant {
            server_key: self.key.clone(),
            version: self.version.clone(),
            tool: tool.into(),
        })
    }
}

static CHECKED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
static VERIFIED: LazyLock<Mutex<Vec<ToolGrant>>> = LazyLock::new(Default::default);
#[cfg(test)]
static PERMISSIONS_TEST: Mutex<()> = Mutex::new(());

fn remember(receipt: String) -> Result<()> {
    let mut set = CHECKED.lock().map_err(|_| CHANGED)?;
    if set.len() > 512 {
        set.clear()
    }
    set.insert(receipt);
    Ok(())
}

fn revoke(server: &Server) -> Result<()> {
    CHECKED
        .lock()
        .map_err(|_| CHANGED)?
        .remove(&server.receipt());
    mark_verified(&server.key, vec![])
}

pub(crate) fn mark_verified(key: &str, grants: Vec<ToolGrant>) -> Result<()> {
    let mut active = VERIFIED.lock().map_err(|_| CHANGED)?;
    active.retain(|g| g.server_key != key);
    active.extend(grants);
    Ok(())
}

pub(crate) fn apply_permissions(db: &KnowledgeBase) -> Result<()> {
    let grants = VERIFIED.lock().map_err(|_| CHANGED)?.clone();
    db.set_verified_tools(&grants).map_err(db_error)
}

pub(crate) fn load(db: &KnowledgeBase) -> Result<Settings> {
    let Some((revision, value)) = db.load_settings().map_err(db_error)? else {
        return Ok(Settings::default());
    };
    let mut result: Settings = serde_json::from_value(value).map_err(|_| INVALID)?;
    result.revision = revision;
    result.validate()?;
    Ok(result)
}

impl Settings {
    fn validate_edits(
        &self,
        db: &KnowledgeBase,
        old: &Self,
        origin: Option<i64>,
        confirmed: &[String],
    ) -> Result<()> {
        let mut inputs = Vec::new();
        if self.audio.model != old.audio.model {
            inputs.push(self.audio.model.as_str());
        }
        for agent in &self.agents {
            if !old.agents.contains(agent) {
                inputs.extend(agent.inputs());
            }
        }
        for server in &self.servers {
            if !old
                .servers
                .iter()
                .any(|s| s.key == server.key && s.inputs() == server.inputs())
            {
                inputs.extend(server.inputs());
            }
        }
        validate_inputs(db, inputs, origin, confirmed)
    }

    pub fn agent(&self) -> Result<Option<&Agent>> {
        if self.active_agent == "codex" {
            return Ok(None);
        }
        self.agents
            .iter()
            .find(|a| a.key == self.active_agent)
            .map(Some)
            .ok_or_else(|| CHANGED.into())
    }

    fn validate(&self) -> Result<()> {
        if !matches!(self.audio.lookback, 20 | 30)
            || self.agents.len() > 32
            || self.servers.len() > 64
            || !matches!(self.codex.summary.as_str(), "auto" | "none")
            || !identifier(&self.codex.effort)
            || (!self.codex.model.is_empty() && !identifier(&self.codex.model))
        {
            return Err(INVALID.into());
        }
        self.agent()?;
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        let mut secrets = HashSet::new();
        for a in &self.agents {
            a.validate()?;
            if !keys.insert(&a.key) {
                return Err(INVALID.into());
            }
        }
        for s in &self.servers {
            s.validate()?;
            if !keys.insert(&s.key)
                || !names.insert((s.name.to_ascii_lowercase(), &s.environment_id))
                || !s.secret_env.is_empty() && !secrets.insert(&s.secret_env)
            {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    fn save(&mut self, db: &KnowledgeBase, old: &Self) -> Result<()> {
        self.validate()?;
        if old.revision != self.revision {
            return Err("Настройки изменились. Откройте их ещё раз.".into());
        }
        for server in self.servers.iter().filter(|s| s.kind != "codex") {
            if !server.enabled
                && old
                    .servers
                    .iter()
                    .any(|s| s.key == server.key && s.receipt() == server.receipt())
            {
                continue;
            }
            server.check_name(&old.servers)?;
            server.check_name(&self.servers)?;
        }
        let checked = CHECKED.lock().map_err(|_| CHANGED)?.clone();
        for agent in &self.agents {
            if !old.agents.contains(agent) {
                agent.verify()?;
                if !checked.contains(&digest(agent)) {
                    return Err("Сначала проверьте агента.".into());
                }
            }
        }
        let mut enabled = Vec::new();
        let mut freshly_checked = HashSet::new();
        for s in &mut self.servers {
            if s.enabled && s.tools.is_empty() {
                return Err("Сначала проверьте подключение к серверу.".into());
            }
            let before = old.servers.iter().find(|o| o.key == s.key);
            s.allowed_tools.sort();
            s.allowed_tools.dedup();
            let same = before.filter(|o| o.receipt() == s.receipt());
            let trusted = checked.contains(&s.receipt());
            if same.is_none() && !trusted {
                return Err("Сначала проверьте подключение к серверу.".into());
            }
            if let Some(prev) =
                same.filter(|o| o.enabled == s.enabled && o.allowed_tools == s.allowed_tools)
            {
                s.version.clone_from(&prev.version);
            } else {
                s.version = digest((self.revision + 1, s.receipt(), s.enabled, &s.allowed_tools));
                if trusted {
                    freshly_checked.insert(s.key.clone());
                }
            }
            if s.enabled {
                for name in &s.allowed_tools {
                    enabled.push(s.grant(name)?)
                }
            }
        }
        let value = serde_json::to_value(&*self).map_err(|_| INVALID)?;
        self.revision = db
            .save_settings(self.revision, &value, &enabled)
            .map_err(db_error)?;
        let mut verified = VERIFIED.lock().map_err(|_| CHANGED)?;
        verified.retain(|g| enabled.contains(g));
        for grant in enabled {
            if !verified.contains(&grant) && freshly_checked.contains(&grant.server_key) {
                verified.push(grant);
            }
        }
        db.set_verified_tools(&verified).map_err(db_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scoped_codex_names_are_reserved_in_saved_settings_and_in_either_draft_order() {
        let _serial = PERMISSIONS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let db = KnowledgeBase::open(dir.path().join("db"), "qa").unwrap();
        let profile = Server {
            key: "codex-Docs".into(),
            name: "Docs".into(),
            kind: "codex".into(),
            environment_id: Some("origin".into()),
            ..Default::default()
        };
        let https = Server {
            key: "custom".into(),
            name: "docs".into(),
            kind: "https".into(),
            url: "https://example.invalid/mcp".into(),
            ..Default::default()
        };
        remember(profile.receipt()).unwrap();
        for custom in [
            https.clone(),
            Server {
                key: "custom".into(),
                name: "docs".into(),
                kind: "stdio".into(),
                path: r"C:\qa\server.exe".into(),
                ..Default::default()
            },
        ] {
            remember(custom.receipt()).unwrap();
            for servers in [
                vec![profile.clone(), custom.clone()],
                vec![custom.clone(), profile.clone()],
            ] {
                let mut draft = Settings {
                    servers,
                    ..Default::default()
                };
                assert_eq!(
                    draft.save(&db, &Settings::default()).unwrap_err(),
                    "Имя уже используется другим сервером MCP."
                );
            }
        }
        let mut saved = Settings {
            servers: vec![profile],
            ..Default::default()
        };
        saved.save(&db, &Settings::default()).unwrap();
        let mut draft = saved.clone();
        draft.servers = vec![https];
        assert_eq!(
            draft.save(&db, &saved).unwrap_err(),
            "Имя уже используется другим сервером MCP."
        );
        draft.servers[0].name = "other".into();
        draft.servers[0].enabled = true;
        draft.servers[0].tools.push(Tool {
            name: "lookup".into(),
            input_schema: json!({"type":"object","properties":{}}),
        });
        remember(draft.servers[0].receipt()).unwrap();
        draft.servers.extend(saved.servers.clone());
        draft.save(&db, &saved).unwrap();
        let mut edited = load(&db).unwrap();
        edited.servers[0].enabled = false;
        edited.save(&db, &draft).unwrap();
        assert!(!load(&db).unwrap().servers[0].enabled);
        let mut legacy = draft;
        legacy.servers[0].name = "docs".into();
        legacy.servers[0].allowed_tools = vec!["lookup".into()];
        let grant = legacy.servers[0].grant("lookup").unwrap();
        db.save_settings(
            edited.revision,
            &json!(legacy),
            std::slice::from_ref(&grant),
        )
        .unwrap();
        mark_verified(&grant.server_key, vec![grant.clone()]).unwrap();
        let saved = load(&db).unwrap();
        let mut disabled = saved.clone();
        disabled.servers[0].enabled = false;
        disabled.save(&db, &saved).unwrap();
        assert!(!VERIFIED.lock().unwrap().contains(&grant));
        let saved = load(&db).unwrap();
        assert!(!saved.servers[0].enabled);
        let mut enabled = saved.clone();
        enabled.servers[0].enabled = true;
        assert!(enabled.save(&db, &saved).is_err());
    }

    #[test]
    fn changing_audio_checks_edited_fields_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = KnowledgeBase::open(dir.path().join("db"), "qa").unwrap();
        let key = db
            .create_meeting_in(
                "Test",
                None,
                None,
                meetyai::knowledge::MeetingContext::Text("context"),
            )
            .unwrap();
        let id = db
            .begin_question(&key, "Name?", None, None, None, false)
            .unwrap();
        db.context_for_turn(&key, id).unwrap();
        db.append_delta(&key, id, "Codex").unwrap();
        db.finish_turn(&key, id, "completed", None).unwrap();
        assert!(db.check_paste(None, "Codex").unwrap().is_some());
        let old = Settings::default();
        let mut next = old.clone();
        next.audio.lookback = 30;
        next.validate_edits(&db, &old, None, &[]).unwrap();
        next.audio.model = "Codex".into();
        assert!(next.validate_edits(&db, &old, None, &[]).is_err());
        next.validate_edits(&db, &old, None, &["Codex".into()])
            .unwrap();
        assert!(
            next.validate_edits(&db, &old, Some(id), &["Codex".into()])
                .is_err()
        );
    }
    #[test]
    fn a_secret_cannot_be_reused_by_a_different_server_during_discovery() {
        let first = Server {
            key: "one".into(),
            kind: "https".into(),
            url: "https://a.invalid".into(),
            secret_env: "MEETYAI_MCP_QA_FIRST".into(),
            ..Server::default()
        };
        let draft = Settings {
            servers: vec![first.clone()],
            ..Settings::default()
        };
        first.reserve_secret(&draft).unwrap();
        let other = Server {
            url: "https://b.invalid".into(),
            ..first.clone()
        };
        assert!(other.reserve_secret(&draft).is_err());
        assert!(other.reserve_secret(&Settings::default()).is_err());
        assert!(
            Server {
                key: "two".into(),
                ..first
            }
            .reserve_secret(&draft)
            .is_err()
        )
    }

    #[test]
    fn changing_audio_cannot_restore_access_after_a_failed_server_check() {
        let _serial = PERMISSIONS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let db = KnowledgeBase::open(dir.path().join("db"), "qa").unwrap();
        let source = Server {
            name: "docs".into(),
            key: "fixture".into(),
            kind: "https".into(),
            url: "https://example.invalid/mcp".into(),
            enabled: true,
            fingerprint: "test".into(),
            allowed_tools: vec!["lookup".into()],
            tools: vec![Tool {
                name: "lookup".into(),
                input_schema: json!({"type":"object","properties":{}}),
            }],
            ..Server::default()
        };
        remember(source.receipt()).unwrap();
        let mut draft = Settings {
            servers: vec![source],
            ..Settings::default()
        };
        draft.save(&db, &Settings::default()).unwrap();
        let grant = draft.servers[0].grant("lookup").unwrap();
        assert!(VERIFIED.lock().unwrap().contains(&grant));
        mark_verified("fixture", vec![]).unwrap();
        let mut audio_only = load(&db).unwrap();
        audio_only.audio.lookback = 30;
        audio_only.save(&db, &draft).unwrap();
        assert!(!VERIFIED.lock().unwrap().contains(&grant));
    }
}
