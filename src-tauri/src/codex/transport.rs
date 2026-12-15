use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tempfile::TempDir;

use super::{INSTRUCTIONS, SERVER, TOOL, search_tool};

use crate::settings::{self, Codex, Server as Profile, identifier};
use serde::Serialize;
type Pending = (Codex, Receiver<Result<Server, String>>);
static LOCAL: Mutex<Option<Pending>> = Mutex::new(None);
static STOPPING: AtomicBool = AtomicBool::new(false);
pub(crate) const CLOSED: &str =
    "Codex App Server закрыл соединение. Проверьте вход и повторите запрос.";
pub(crate) const TIMEOUT: &str = "Истекло время ожидания Codex. Повторите запрос.";
const PROTOCOL: &str = "Установленный Codex вернул несовместимый ответ App Server.";
const STARTUP: Duration = Duration::from_secs(25);
const NO_ACCESS: &str = "Проверьте регистрацию и разрешения MCP-сервера в Codex.";
const NO_MODEL: &str = "Модель или уровень рассуждения недоступны. Проверьте выбор в настройках.";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Model {
    id: String,
    efforts: Vec<String>,
    default_effort: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Account {
    pub signed_in: bool,
    models: Vec<Model>,
    pub servers: Vec<Profile>,
}

impl Account {
    pub fn choose(&self, wanted: &Codex) -> Result<Codex, String> {
        if !self.signed_in {
            return Err("Сначала войдите в Codex в настройках.".into());
        }
        select_model(&self.models, wanted)
    }
}

fn select_model(models: &[Model], wanted: &Codex) -> Result<Codex, String> {
    let model = if wanted.model.is_empty() {
        models
            .iter()
            .find(|m| m.id == "gpt-5.6-luna")
            .or_else(|| models.first())
    } else {
        models.iter().find(|m| m.id == wanted.model)
    }
    .ok_or(NO_MODEL)?;
    let effort = if model.efforts.contains(&wanted.effort) {
        wanted.effort.clone()
    } else if wanted.model.is_empty() && wanted.effort == "low" {
        model.default_effort.clone()
    } else {
        return Err(NO_MODEL.into());
    };
    Ok(Codex {
        model: model.id.clone(),
        effort,
        summary: wanted.summary.clone(),
    })
}

pub(crate) fn warm_up() {
    prepare(None);
}

pub(super) fn prepare(previous: Option<Box<Server>>) {
    let Ok(mut ready) = LOCAL.lock() else { return };
    if STOPPING.load(Ordering::Acquire) || ready.is_some() {
        return;
    }
    let Ok(data) = crate::meetings::database().and_then(|db| settings::load(&db)) else {
        return;
    };
    if data.active_agent != "codex" {
        return;
    }
    let (tx, rx) = mpsc::channel();
    *ready = Some((data.codex.clone(), rx));
    std::thread::spawn(move || {
        let result = match previous {
            Some(server) => (*server)
                .reset(&data.codex)
                .or_else(|_| Server::for_model(&data.codex, &STOPPING)),
            None => Server::for_model(&data.codex, &STOPPING),
        };
        let _ = tx.send(result);
    });
}

pub(crate) fn clear() {
    if let Ok(mut ready) = LOCAL.lock() {
        ready.take();
    }
}

pub(crate) fn shutdown() {
    STOPPING.store(true, Ordering::Release);
    clear();
}

fn receive<T>(rx: &Receiver<T>, cancel: &AtomicBool, deadline: Instant) -> Result<T, String> {
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Ответ остановлен".into());
        }
        if Instant::now() >= deadline {
            return Err(TIMEOUT.into());
        }
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Disconnected) => return Err(CLOSED.into()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

pub struct Server {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    early: VecDeque<Value>,
    dir: TempDir,
    pub options: Codex,
    pub thread: String,
    pub turn: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn codex_command(handbook: bool) -> Command {
    let mut cmd = Command::new("codex");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.env_clear();
    for (key, val) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if matches!(
            name.as_str(),
            "SYSTEMROOT"
                | "WINDIR"
                | "USERPROFILE"
                | "USERNAME"
                | "PROGRAMDATA"
                | "LOCALAPPDATA"
                | "APPDATA"
                | "TEMP"
                | "TMP"
                | "PATH"
                | "PATHEXT"
                | "PROGRAMFILES"
                | "PROGRAMFILES(X86)"
                | "COMSPEC"
                | "SYSTEMDRIVE"
                | "HOME"
                | "CODEX_HOME"
                | "HTTPS_PROXY"
                | "HTTP_PROXY"
                | "NO_PROXY"
        ) || (handbook && name == "HANDBOOK_AGENT_TOKEN")
        {
            cmd.env(key, val);
        }
    }
    cmd
}

fn command(handbook: bool) -> Command {
    let mut cmd = codex_command(handbook);
    cmd.args(["app-server", "--listen", "stdio://"]);
    for setting in [
        "features.shell_tool=false",
        "features.shell_snapshot=false",
        "features.apps=false",
        "features.plugins=false",
        "features.hooks=false",
        "features.memories=false",
        "features.code_mode=false",
        "features.in_app_browser=false",
        "agents.enabled=false",
        "features.skip_host_skill_discovery=true",
        "web_search=\"disabled\"",
        "history.persistence=\"none\"",
        "project_doc_max_bytes=0",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd
}

fn permits(profile: &Value, tool: &str) -> bool {
    let listed = |names: &Value| {
        names
            .as_array()
            .is_some_and(|list| list.iter().any(|t| t == tool))
    };
    profile.is_object()
        && profile["enabled"] != false
        && (profile["enabled_tools"].is_null() || listed(&profile["enabled_tools"]))
        && !listed(&profile["disabled_tools"])
        && profile["tools"][tool]["enabled"] != false
        && (!profile["disabled_tools"].is_object())
}

fn profiles(config: &Value) -> Result<Vec<Profile>, String> {
    let mut out = Vec::new();
    for (name, profile) in config["mcp_servers"].as_object().into_iter().flatten() {
        if !identifier(name) || name.contains('.') {
            return Err(NO_ACCESS.into());
        }
        if profile["enabled"] == false {
            continue;
        }
        let key = format!("codex-{name}");
        out.push(Profile {
            key,
            name: name.into(),
            kind: "codex".into(),
            fingerprint: settings::digest((&config["profile"], name, profile)),
            ..Default::default()
        });
    }
    Ok(out)
}

fn registered_profile(config: &Value, wanted: &Profile) -> Result<Profile, String> {
    let first_handbook =
        wanted.handbook() && wanted.version.is_empty() && wanted.fingerprint.is_empty();
    profiles(config)?
        .into_iter()
        .find(|s| {
            s.key == wanted.key
                && s.name == wanted.name
                && (s.fingerprint == wanted.fingerprint || first_handbook)
        })
        .ok_or(NO_ACCESS.into())
}

fn trace_id(value: &Value) -> Result<String, String> {
    Ok(value
        .as_str()
        .filter(|s| identifier(s))
        .ok_or(PROTOCOL)?
        .to_owned())
}

fn restrictions(config: &Value, selected: Option<&str>) -> Result<Map<String, Value>, String> {
    let mut options = Map::new();
    for name in config["mcp_servers"]
        .as_object()
        .into_iter()
        .flat_map(|s| s.keys())
    {
        if !identifier(name) || name.contains('.') {
            return Err(NO_ACCESS.into());
        }
        if Some(name.as_str()) != selected {
            options.insert(format!("mcp_servers.{name}.enabled"), json!(false));
        }
    }
    if selected == Some(SERVER) {
        let profile = &config["mcp_servers"][SERVER];
        if !permits(profile, TOOL)
            || !profile["url"]
                .as_str()
                .is_some_and(|s| s.starts_with("https://"))
        {
            return Err(NO_ACCESS.into());
        }
        options.insert(format!("mcp_servers.{SERVER}.enabled_tools"), json!([TOOL]));
    }
    Ok(options)
}

fn registration<'a>(
    inventory: &'a [Value],
    name: &str,
    scope: Option<&str>,
) -> Result<&'a Value, String> {
    let mut entries = inventory
        .iter()
        .filter(|p| p["name"] == name && scope.is_none_or(|s| p["environmentId"] == s));
    let item = entries.next().ok_or(NO_ACCESS)?;
    if entries.next().is_some()
        || !item["toolsError"].is_null()
        || !item["tools"].is_object()
        || item["authStatus"] == "notLoggedIn"
        || item
            .get("runtimeStatus")
            .is_some_and(|status| status != "connected")
    {
        return Err(NO_ACCESS.into());
    }
    Ok(item)
}

impl Server {
    fn start(handbook: bool, cancel: &AtomicBool) -> Result<Self, String> {
        let start = Instant::now();
        let deadline = start + STARTUP;
        let dir = tempfile::Builder::new()
            .prefix("meetyai-")
            .tempdir()
            .map_err(|_| "Не удалось создать рабочую папку Codex.")?;
        let mut child = command(handbook)
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(
                |_| "Не удалось запустить Codex App Server. Проверьте установку codex и PATH.",
            )?;
        let stdin = child.stdin.take().ok_or(CLOSED)?;
        let stdout = child.stdout.take().ok_or(CLOSED)?;
        let (tx, messages) = mpsc::sync_channel(1024);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(value) = serde_json::from_str(&line) else {
                    break;
                };
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let mut server = Self {
            child,
            stdin,
            messages,
            early: VecDeque::new(),
            dir,
            options: Codex::default(),
            thread: String::new(),
            turn: String::new(),
        };
        server.send(json!({"id":1,"method":"initialize","params":{
            "clientInfo":{"name":"meetyai","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }}))?;
        server.response(1, cancel, deadline)?;
        server.send(json!({"method":"initialized"}))?;

        crate::metrics::elapsed(
            if handbook {
                "mcp.start"
            } else {
                "server.start"
            },
            start,
        );
        Ok(server)
    }

    fn call(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Value, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Запрос отменён".into());
        }
        self.send(json!({"id":id,"method":method,"params":params}))?;
        self.response(id, cancel, deadline)
    }

    fn pages(
        &mut self,
        method: &str,
        mut params: Value,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        for _ in 0..100 {
            let mut response = self.call(3, method, params.clone(), cancel, deadline)?;
            out.append(response["data"].as_array_mut().ok_or(PROTOCOL)?);
            if response["nextCursor"].is_null() {
                return Ok(out);
            }
            params["cursor"] = response["nextCursor"].take();
        }
        Err(PROTOCOL.into())
    }

    fn config(&mut self, cancel: &AtomicBool, deadline: Instant) -> Result<Value, String> {
        let config = self.call(
            2,
            "config/read",
            json!({"includeLayers":false}),
            cancel,
            deadline,
        )?["config"]
            .take();
        if !config.is_object() {
            return Err(PROTOCOL.into());
        }
        Ok(config)
    }

    fn account(
        &mut self,
        config: &Value,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Account, String> {
        let started = Instant::now();
        let auth = self.call(
            9,
            "account/read",
            json!({"refreshToken":false}),
            cancel,
            deadline,
        )?;
        crate::metrics::elapsed("account.read", started);
        let signed_in = auth["account"].is_object() || auth["requiresOpenaiAuth"] == false;
        let models = if signed_in {
            self.models(cancel, deadline)?
        } else {
            Vec::new()
        };
        Ok(Account {
            signed_in,
            models,
            servers: profiles(config)?,
        })
    }

    fn models(&mut self, cancel: &AtomicBool, deadline: Instant) -> Result<Vec<Model>, String> {
        let mut models = Vec::new();
        for model in self.pages("model/list", json!({}), cancel, deadline)? {
            let Some(id) = model["id"].as_str().filter(|id| identifier(id)) else {
                continue;
            };
            let efforts = model["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    e["reasoningEffort"]
                        .as_str()
                        .filter(|v| identifier(v))
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>();
            if efforts.is_empty() {
                continue;
            }
            let default_effort = model["defaultReasoningEffort"]
                .as_str()
                .filter(|s| efforts.iter().any(|e| e == s))
                .unwrap_or(&efforts[0])
                .to_owned();
            models.push(Model {
                id: id.into(),
                efforts,
                default_effort,
            });
        }
        Ok(models)
    }

    pub fn inspect() -> Result<Account, String> {
        let mut server = Self::start(false, &STOPPING)?;
        let deadline = Instant::now() + STARTUP;
        let config = server.config(&STOPPING, deadline)?;
        server.account(&config, &STOPPING, deadline)
    }

    fn attach(
        &mut self,
        config: &Value,
        selected: Option<&str>,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Vec<Value>, String> {
        let mut restricted = restrictions(config, selected)?;
        if selected.is_none() {
            restricted.insert("model_reasoning_effort".into(), json!(self.options.effort));
            restricted.insert(
                "model_reasoning_summary".into(),
                json!(self.options.summary),
            );
        }
        let params = json!({"cwd":self.dir.path(),"ephemeral":true,"sandbox":"read-only",
            "model":selected.is_none().then_some(&self.options.model),"approvalPolicy":"never",
            "environments":[],"config":restricted,"baseInstructions":INSTRUCTIONS,
            "developerInstructions":"Отвечай по-русски.","dynamicTools":if selected.is_none(){vec![search_tool()]}else{vec![]}});
        let started = Instant::now();
        let reply = self.call(4, "thread/start", params, cancel, deadline)?;
        crate::metrics::elapsed("thread.start", started);
        if selected.is_none()
            && (reply["model"] != self.options.model
                || reply["reasoningEffort"] != self.options.effort)
        {
            return Err(NO_MODEL.into());
        }
        self.thread = trace_id(&reply["thread"]["id"])?;
        let inventory = loop {
            let rows = self.pages(
                "mcpServerStatus/list",
                json!({"threadId":self.thread,"detail":"toolsAndAuthOnly"}),
                cancel,
                deadline,
            )?;
            if !selected.is_some_and(|name| {
                rows.iter()
                    .any(|row| row["name"] == name && row["runtimeStatus"] == "starting")
            }) {
                break rows;
            }
            if Instant::now() >= deadline {
                return Err(TIMEOUT.into());
            }
            std::thread::sleep(Duration::from_millis(75));
        };
        if inventory.iter().any(|p| {
            p["tools"].as_object().is_some_and(|m| !m.is_empty()) && p["name"].as_str() != selected
        }) {
            return Err(NO_ACCESS.into());
        }
        Ok(inventory)
    }

    fn for_model(wanted: &Codex, cancel: &AtomicBool) -> Result<Self, String> {
        Self::start(false, cancel)?.configure(wanted, cancel)
    }

    fn configure(mut self, wanted: &Codex, cancel: &AtomicBool) -> Result<Self, String> {
        let deadline = Instant::now() + STARTUP;
        let config = self.config(cancel, deadline)?;
        let models = self.models(cancel, deadline)?;
        self.options = select_model(&models, wanted)?;
        self.attach(&config, None, cancel, deadline)?;
        Ok(self)
    }

    fn reset(mut self, wanted: &Codex) -> Result<Self, String> {
        let before = Instant::now();
        let old_thread = std::mem::take(&mut self.thread);
        self.call(
            11,
            "thread/unsubscribe",
            json!({"threadId":old_thread}),
            &STOPPING,
            before + Duration::from_secs(2),
        )?;
        self.early.clear();
        self.turn.clear();
        let fresh = self.configure(wanted, &STOPPING)?;
        if fresh.thread == old_thread {
            return Err(PROTOCOL.into());
        }
        crate::metrics::elapsed("server.reuse", before);
        Ok(fresh)
    }
    pub fn acquire(wanted: &Codex, cancel: &AtomicBool) -> Result<Self, String> {
        let start = Instant::now();
        let pending = LOCAL.lock().map_err(|_| CLOSED)?.take();
        if let Some((key, rx)) = pending
            && &key == wanted
            && let Ok(Ok(mut server)) = receive(&rx, cancel, start + STARTUP)
            && matches!(server.child.try_wait(), Ok(None))
        {
            crate::metrics::elapsed("server.ready", start);
            return Ok(server);
        }
        let server = Self::for_model(wanted, cancel)?;
        crate::metrics::elapsed("server.cold", start);
        Ok(server)
    }

    pub fn connect(wanted: &Profile, cancel: &AtomicBool) -> Result<(Self, Profile), String> {
        let mut server = Self::start(wanted.name == SERVER, cancel)?;
        let deadline = Instant::now() + STARTUP;
        let config = server.config(cancel, deadline)?;
        let mut profile = registered_profile(&config, wanted)?;
        let inventory = server.attach(&config, Some(&profile.name), cancel, deadline)?;
        let row = registration(&inventory, &profile.name, wanted.environment_id.as_deref())?;
        if !row["environmentId"].is_null() {
            let scope = row["environmentId"]
                .as_str()
                .filter(|v| v.len() <= 160 && !v.is_empty() && super::safety::check(v).is_ok())
                .ok_or(NO_ACCESS)?;
            profile.environment_id = Some(scope.into());
        }
        let raw = row["tools"]
            .as_object()
            .ok_or(NO_ACCESS)?
            .iter()
            .filter(|(name, t)| {
                t["name"] == name.as_str() && permits(&config["mcp_servers"][&profile.name], name)
            })
            .map(|(_, t)| t.clone())
            .collect();
        profile.tools = settings::read_tools(raw, profile.handbook())?;
        Ok((server, profile))
    }

    fn verify_registration(
        &mut self,
        profile: &Profile,
        tool: &str,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<(), String> {
        let config = self.config(cancel, deadline)?;
        registered_profile(&config, profile)?;
        if !permits(&config["mcp_servers"][&profile.name], tool) {
            return Err(NO_ACCESS.into());
        }
        let inventory = self.pages(
            "mcpServerStatus/list",
            json!({"threadId":self.thread,"detail":"toolsAndAuthOnly"}),
            cancel,
            deadline,
        )?;
        let item = registration(&inventory, &profile.name, profile.environment_id.as_deref())?;
        if item["environmentId"].as_str() != profile.environment_id.as_deref() {
            return Err(NO_ACCESS.into());
        }
        let tools = settings::read_tools(vec![item["tools"][tool].clone()], profile.handbook())?;
        if !tools
            .iter()
            .any(|t| t.name == tool && profile.tools.contains(t))
        {
            return Err(NO_ACCESS.into());
        }
        Ok(())
    }

    pub fn invoke(
        &mut self,
        profile: &Profile,
        tool: &str,
        args: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + STARTUP;
        self.verify_registration(profile, tool, cancel, deadline)?;
        let result = self.call(
            8,
            "mcpServer/tool/call",
            json!({"threadId":self.thread,"environmentId":profile.environment_id,
            "server":profile.name,"tool":tool,"arguments":args}),
            cancel,
            deadline,
        )?;
        self.verify_registration(profile, tool, cancel, deadline)?;
        Ok(result)
    }

    pub fn begin(
        &mut self,
        prompt: Value,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<(), String> {
        let params = json!({"threadId":self.thread,"model":self.options.model,"effort":self.options.effort,"summary":self.options.summary,
            "input":[{"type":"text","text":prompt.to_string()}]});
        let start = Instant::now();
        let reply = self.call(6, "turn/start", params, cancel, deadline)?;
        crate::metrics::elapsed("turn.start", start);
        self.turn = trace_id(&reply["turn"]["id"])?;
        Ok(())
    }

    pub fn interrupt(&mut self) {
        if self.turn.is_empty() {
            return;
        }
        let _ = self.send(json!({"id":7,"method":"turn/interrupt","params":{
            "threadId":self.thread,"turnId":self.turn
        }}));
        let _ = self.response(
            7,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_millis(350),
        );
    }

    pub fn send(&mut self, message: Value) -> Result<(), String> {
        writeln!(self.stdin, "{message}")
            .and_then(|_| self.stdin.flush())
            .map_err(|_| CLOSED.to_owned())
    }

    pub fn next(&mut self, cancel: &AtomicBool, deadline: Instant) -> Result<Value, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Ответ остановлен".into());
        }
        if let Some(message) = self.early.pop_front() {
            return Ok(message);
        }
        receive(&self.messages, cancel, deadline)
    }

    fn response(
        &mut self,
        id: u64,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Value, String> {
        loop {
            let mut message = receive(&self.messages, cancel, deadline)?;
            if message["id"] == id && message.get("method").is_none() {
                if let Some(error) = message.get("error") {
                    return Err(failure(error));
                }
                return Ok(message["result"].take());
            }
            if id == 6
                && message["params"]["threadId"] == self.thread
                && message.get("method").is_some()
            {
                if self.early.len() >= 512 {
                    return Err(PROTOCOL.into());
                }
                self.early.push_back(message);
            }
        }
    }
}

pub fn failure(error: &Value) -> String {
    let description = error.to_string().to_ascii_lowercase();
    if [
        "unauthorized",
        "401",
        "not logged",
        "login",
        "sign in",
        "authentication",
    ]
    .iter()
    .any(|s| description.contains(s))
    {
        "Codex не авторизован. Войдите в Codex и повторите запрос.".into()
    } else if description.contains("403")
        || description.contains("denied")
        || description.contains("forbidden")
    {
        "Codex отказал в доступе. Проверьте права и повторите запрос.".into()
    } else if description.contains("429") || description.contains("limit") {
        "Достигнут лимит Codex. Повторите запрос позже.".into()
    } else if description.contains("modelnotfound") {
        "Выбранная модель недоступна в учётной записи Codex.".into()
    } else if description.contains("timeout") || description.contains("timed out") {
        TIMEOUT.into()
    } else if description.contains("network")
        || description.contains("connect")
        || description.contains("stream")
    {
        "Соединение с Codex прервано. Проверьте сеть и повторите запрос.".into()
    } else {
        "Codex не смог выполнить запрос. Проверьте подключение и повторите попытку.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_result_requires_the_same_environment_after_call() {
        let binary = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(crate::program::fixture(binary.path()))
            .arg("hold")
            .env_clear()
            .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, messages) = mpsc::channel();
        let mut app = Server {
            stdin: child.stdin.take().unwrap(),
            child,
            messages,
            early: VecDeque::new(),
            dir,
            options: Codex::default(),
            thread: "test".into(),
            turn: String::new(),
        };
        let config = json!({"mcp_servers":{"docs":{"command":"sample.exe"}}});
        let tool = json!({"name":"lookup","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object"}});
        let mut profile = profiles(&config).unwrap().pop().unwrap();
        profile.environment_id = Some("origin".into());
        profile.tools = settings::read_tools(vec![tool.clone()], false).unwrap();
        let inventory = |scope: &str| json!({"id":3,"result":{"data":[{"name":"docs","environmentId":scope,"tools":{"lookup":tool}}]}});
        let config_read = json!({"id":2,"result":{"config":config}});
        for scope in ["origin", "replacement"] {
            for response in [
                config_read.clone(),
                inventory("origin"),
                json!({"id":8,"result":{"content":[{"type":"text","text":"sample"}]}}),
                config_read.clone(),
                inventory(scope),
            ] {
                tx.send(response).unwrap();
            }
            let result = app.invoke(&profile, "lookup", &json!({}), &AtomicBool::new(false));
            if scope == "origin" {
                assert_eq!(result.unwrap()["content"][0]["text"], "sample");
            } else {
                assert_eq!(result.unwrap_err(), NO_ACCESS);
            }
        }
    }
    #[test]
    fn rejects_a_replaced_profile_before_starting_its_thread() {
        let mut config = json!({"mcp_servers":{"docs":{"command":"first.exe"}}});
        let wanted = profiles(&config).unwrap().pop().unwrap();
        assert_eq!(registered_profile(&config, &wanted).unwrap(), wanted);
        config["mcp_servers"]["docs"]["command"] = json!("other.exe");
        assert!(registered_profile(&config, &wanted).is_err());
        config["mcp_servers"]["docs"]["enabled"] = json!(false);
        assert!(registered_profile(&config, &wanted).is_err());
    }
    #[test]
    fn trace_identifiers_cannot_contain_private_data() {
        let id = "019c6e27-e55b-73d1-87d8-4e01f1f75043";
        assert_eq!(trace_id(&json!(id)).unwrap(), id);
        for bad in [
            json!("sk-private"),
            json!("secret"),
            json!("Bearer synthetic"),
            json!(""),
            json!("a".repeat(129)),
            Value::Null,
        ] {
            assert_eq!(trace_id(&bad).unwrap_err(), PROTOCOL);
        }
    }
    #[test]
    fn meeting_profile_respects_configured_tool_restrictions() {
        let mut p = json!({"url":"https://example.test/mcp","enabled_tools":["other"]});
        assert!(!permits(&p, TOOL));
        p["enabled_tools"] = json!([TOOL]);
        assert!(permits(&p, TOOL));
        p["disabled_tools"] = json!([TOOL]);
        assert!(!permits(&p, TOOL));
        p["disabled_tools"] = json!([]);
        p["tools"][TOOL]["enabled"] = json!(false);
        assert!(!permits(&p, TOOL));
    }
    #[test]
    fn exact_registration_or_unique_legacy_name_only() {
        let items = [
            json!({"name":"docs","environmentId":"a","tools":{}}),
            json!({"name":"docs","environmentId":"b","tools":{}}),
        ];
        assert!(registration(&items, "docs", None).is_err());
        assert_eq!(
            registration(&items, "docs", Some("b")).unwrap()["environmentId"],
            "b"
        );
        assert!(registration(&items, "docs", Some("c")).is_err());
        assert!(registration(&items[..1], "docs", None).is_ok());
        for status in ["failed", "authenticationRequired", "disabled", "cancelled"] {
            let cached = json!({"name":"docs","tools":{"lookup":{}},"runtimeStatus":status});
            assert!(registration(&[cached], "docs", None).is_err());
        }
        let unsigned = json!({"name":"docs","tools":{"lookup":{}},"authStatus":"notLoggedIn"});
        assert!(registration(&[unsigned], "docs", None).is_err());
    }
}
