use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::codex::safety;
use crate::program;
use crate::settings::{Server, digest};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "Проверьте адрес, программу и параметры подключения MCP.";
const CHANGED: &str = "Подключение MCP изменилось. Проверьте его заново.";
const SECRET: &str =
    "Проверьте выделенную переменную MEETYAI_MCP_. Значение не передавайте в параметрах.";
const DENIED: &str = "Инструмент MCP недоступен для чтения.";
const PROTOCOL: &str = "Сервер MCP вернул неподдерживаемый ответ.";
pub(crate) const HTTP: &str =
    "Не удалось получить ответ MCP по HTTPS. Проверьте адрес, доступ и сертификат.";
const CANCELLED: &str = "Запрос MCP отменён.";
const LIMIT: usize = 1024 * 1024;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn validate_secret_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.strip_prefix("MEETYAI_MCP_").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix.len() <= 100
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        })
    {
        return Ok(());
    }
    Err(SECRET.into())
}

fn validate_url(raw: &str) -> Result<()> {
    let url = url::Url::parse(raw).map_err(|_| INVALID)?;
    if !raw
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || raw.len() > 2048
        || raw.contains(['@', '\\'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(INVALID.into());
    }
    safety::check(raw)?;
    for (key, value) in url.query_pairs() {
        let normalized = key.to_ascii_lowercase().replace(['-', '_'], "");
        if [
            "auth",
            "token",
            "pass",
            "key",
            "secret",
            "sign",
            "credential",
            "bearer",
            "session",
        ]
        .iter()
        .any(|mark| normalized.contains(mark))
            || normalized == "sig"
        {
            return Err(INVALID.into());
        }
        safety::check(&value)?;
    }
    Ok(())
}

fn binding(server: &Server) -> Result<(String, String)> {
    validate_secret_name(&server.secret_env)?;
    let binary = match server.kind.as_str() {
        "stdio" if server.url.is_empty() => {
            program::fingerprint("stdio", &server.path, &server.args)?
        }
        "https" if server.path.is_empty() && server.args.is_empty() => {
            validate_url(&server.url)?;
            String::new()
        }
        _ => return Err(INVALID.into()),
    };
    let id = digest((
        &server.kind,
        &server.key,
        &server.name,
        &server.url,
        &server.secret_env,
        &binary,
    ));
    Ok((id, binary))
}

pub(crate) fn fingerprint(server: &Server) -> Result<String> {
    Ok(binding(server)?.0)
}

fn check_values(value: &Value, secret: Option<&str>, session: Option<&str>) -> Result<()> {
    let check = |s: &str| {
        if session.is_some_and(|id| s.contains(id)) {
            return Err(PROTOCOL.into());
        }
        if secret.is_some_and(|v| s.contains(v)) {
            return Err(SECRET.into());
        }
        safety::check(s)
    };
    if let Some(parts) = value.get("content").and_then(Value::as_array) {
        let joined: String = parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .map(str::trim)
            .collect();
        check(&joined)?;
    }
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                check(name)?;
                check_values(child, secret, session)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                check_values(child, secret, session)?;
            }
        }
        Value::String(s) => check(s)?,
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct ExpectedReply {
    id: u64,
    method: &'static str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RpcFailure {
    jsonrpc: String,
    id: u64,
    error: RpcError,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RpcError {
    code: i64,
    #[serde(rename = "message")]
    _message: String,
    #[serde(rename = "data")]
    _data: Option<serde::de::IgnoredAny>,
}

fn message(bytes: &[u8], expected: ExpectedReply) -> Result<Option<Value>> {
    if bytes.len() > LIMIT {
        return Err(PROTOCOL.into());
    }
    let mut envelope: Value = serde_json::from_slice(bytes).map_err(|_| PROTOCOL)?;
    if envelope.get("error").is_some() {
        if expected.method == "tools/call"
            && let Ok(failure) = serde_json::from_slice::<RpcFailure>(bytes)
            && failure.jsonrpc == "2.0"
            && failure.id == expected.id
            && failure.error.code == -32602
        {
            return Ok(Some(json!({"isError":true})));
        }
        return Err(PROTOCOL.into());
    }
    if envelope["jsonrpc"] != "2.0" {
        return Err(PROTOCOL.into());
    }
    if envelope.get("id").is_none()
        && envelope["method"]
            .as_str()
            .is_some_and(|s| s.starts_with("notifications/"))
    {
        return Ok(None);
    }
    if envelope["id"].as_u64() != Some(expected.id)
        || envelope.get("method").is_some()
        || !envelope["result"].is_object()
    {
        return Err(PROTOCOL.into());
    }
    Ok(Some(envelope["result"].take()))
}

fn read_http(
    response: ureq::Response,
    expected: ExpectedReply,
    cancel: &AtomicBool,
) -> Result<Value> {
    let kind = response.content_type().to_ascii_lowercase();
    let mut reader = BufReader::new(response.into_reader().take(LIMIT as u64 + 1));
    let mut data = Vec::new();
    match kind.as_str() {
        "application/json" => {
            reader.read_to_end(&mut data).map_err(|_| HTTP)?;
            message(&data, expected)?.ok_or_else(|| PROTOCOL.into())
        }
        "text/event-stream" => {
            let mut line = String::new();
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err(CANCELLED.into());
                }
                line.clear();
                if reader.read_line(&mut line).map_err(|_| HTTP)? == 0 {
                    return Err(PROTOCOL.into());
                }
                let line = line.trim_end_matches(['\r', '\n']);
                if line.is_empty() && !data.is_empty() {
                    if !data.iter().all(u8::is_ascii_whitespace)
                        && let Some(result) = message(&data, expected)?
                    {
                        return Ok(result);
                    }
                    data.clear();
                } else if let Some(part) = line.strip_prefix("data:") {
                    data.extend_from_slice(part.strip_prefix(' ').unwrap_or(part).as_bytes());
                    data.push(b'\n');
                }
            }
        }
        _ => Err(PROTOCOL.into()),
    }
}

struct Http {
    agent: ureq::Agent,
    url: String,
    session: Option<String>,
}

fn http_agent() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(0)
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
}

impl Http {
    fn send(
        &mut self,
        payload: Vec<u8>,
        expected: Option<ExpectedReply>,
        version: &str,
        secret: Option<&str>,
        cancel: &AtomicBool,
        remaining: Duration,
    ) -> Result<Value> {
        let timeout = remaining.min(Duration::from_secs(15));
        let deadline = Instant::now() + timeout;
        let mut request = self
            .agent
            .post(&self.url)
            .timeout(timeout)
            .set("Accept", "application/json, text/event-stream")
            .set("Content-Type", "application/json");
        if !version.is_empty() {
            request = request.set("MCP-Protocol-Version", version);
        }
        if let Some(session) = &self.session {
            request = request.set("Mcp-Session-Id", session);
        }
        if let Some(value) = secret {
            request = request.set("Authorization", &format!("Bearer {value}"));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(Self::exchange(request, &payload, expected, &stopped));
            })
            .map_err(|_| HTTP)?;
        let (result, session) = loop {
            if cancel.load(Ordering::Acquire) {
                stop.store(true, Ordering::Release);
                return Err(CANCELLED.into());
            }
            if Instant::now() >= deadline {
                stop.store(true, Ordering::Release);
                return Err(HTTP.into());
            }
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(reply) => break reply?,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(HTTP.into()),
            }
        };
        if let Some(session) = session {
            if session.is_empty()
                || session.len() > 2048
                || !session.bytes().all(|c| c.is_ascii_graphic())
                || (!version.is_empty() && self.session.as_ref() != Some(&session))
            {
                return Err(PROTOCOL.into());
            }
            self.session = Some(session);
        }
        Ok(result)
    }

    fn exchange(
        request: ureq::Request,
        payload: &[u8],
        expected: Option<ExpectedReply>,
        stop: &AtomicBool,
    ) -> Result<(Value, Option<String>)> {
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        let response = request.send_bytes(payload).map_err(|_| HTTP)?;
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        let session = response.header("Mcp-Session-Id").map(str::to_owned);
        let result = match (expected, response.status()) {
            (Some(expected), 200) => read_http(response, expected, stop),
            (None, 202 | 204) => Ok(Value::Null),
            _ => Err(HTTP.into()),
        }?;
        Ok((result, session))
    }
}

enum Transport {
    Local {
        process: program::Process,
        pending: Vec<u8>,
    },
    Https(Http),
}

pub(crate) struct Client {
    transport: Transport,
    secret: Option<String>,
    deadline: Instant,
    version: String,
    id: u64,
    allowed: HashSet<String>,
    listed: HashSet<String>,
}

pub(crate) fn connect(server: &Server, cancel: &AtomicBool) -> Result<Client> {
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED.into());
    }
    let (fingerprint, binary) = binding(server)?;
    if fingerprint != server.fingerprint {
        return Err(CHANGED.into());
    }
    let secret = if server.secret_env.is_empty() {
        None
    } else {
        let value = std::env::var(&server.secret_env).map_err(|_| SECRET)?;
        if value.is_empty()
            || value.len() > 4096
            || !value.bytes().all(|c| c.is_ascii_graphic())
            || server.url.contains(&value)
            || server.path.contains(&value)
            || server.args.iter().any(|a| a.contains(&value))
        {
            return Err(SECRET.into());
        }
        Some(value)
    };
    let transport = match server.kind.as_str() {
        "stdio" => {
            let auth = secret
                .as_deref()
                .map(|value| (server.secret_env.as_str(), value));
            let process =
                program::Process::stdio(&server.path, &server.args, &binary, auth, cancel)?;
            Transport::Local {
                process,
                pending: Vec::new(),
            }
        }
        "https" => Transport::Https(Http {
            agent: http_agent().build(),
            url: server.url.clone(),
            session: None,
        }),
        _ => return Err(INVALID.into()),
    };
    Client::initialize(transport, secret, server, cancel)
}

impl Client {
    fn initialize(
        transport: Transport,
        secret: Option<String>,
        server: &Server,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mut client = Self {
            transport,
            secret,
            deadline: Instant::now() + Duration::from_secs(45),
            version: String::new(),
            id: 0,
            listed: HashSet::new(),
            allowed: server
                .allowed_tools
                .iter()
                .filter(|_| server.enabled)
                .cloned()
                .collect(),
        };
        let hello = client.request(
            "initialize",
            json!({
                "protocolVersion": VERSIONS[0], "capabilities": {},
                "clientInfo": {"name": "MeetyAI", "version": env!("CARGO_PKG_VERSION")}
            }),
            cancel,
        )?;
        let version = hello["protocolVersion"]
            .as_str()
            .filter(|v| VERSIONS.contains(v))
            .ok_or(PROTOCOL)?;
        if !hello["capabilities"]["tools"].is_object() {
            return Err(PROTOCOL.into());
        }
        client.version = version.to_owned();
        client.request("notifications/initialized", json!({}), cancel)?;
        Ok(client)
    }

    fn request(
        &mut self,
        method: &'static str,
        params: Value,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        let remaining = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or("Превышено время ожидания MCP.")?;
        let mut request = json!({"jsonrpc":"2.0","method":method,"params":params});
        let expected = if method == "notifications/initialized" {
            None
        } else {
            self.id += 1;
            request["id"] = self.id.into();
            Some(ExpectedReply {
                id: self.id,
                method,
            })
        };
        let mut payload = serde_json::to_vec(&request).map_err(|_| PROTOCOL)?;
        if payload.len() > LIMIT {
            return Err(PROTOCOL.into());
        }
        let result = match &mut self.transport {
            Transport::Https(http) => http.send(
                payload,
                expected,
                &self.version,
                self.secret.as_deref(),
                cancel,
                remaining,
            )?,
            Transport::Local { process, pending } => {
                payload.push(b'\n');
                process.send(payload, cancel)?;
                let Some(expected) = expected else {
                    return Ok(Value::Null);
                };
                loop {
                    if cancel.load(Ordering::Acquire) {
                        return Err(CANCELLED.into());
                    }
                    if let Some(end) = pending.iter().position(|&b| b == b'\n') {
                        let item = message(&pending[..end], expected)?;
                        pending.drain(..=end);
                        if let Some(result) = item {
                            break result;
                        }
                    } else {
                        if pending.len() > LIMIT {
                            return Err(PROTOCOL.into());
                        }
                        pending.extend(process.read(cancel)?.ok_or(PROTOCOL)?);
                    }
                }
            }
        };
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        let session = match &self.transport {
            Transport::Https(http) => http.session.as_deref(),
            Transport::Local { .. } => None,
        };
        check_values(&result, self.secret.as_deref(), session)?;
        Ok(result)
    }

    pub(crate) fn tools(&mut self, cancel: &AtomicBool) -> Result<Vec<Value>> {
        self.listed.clear();
        let mut tools = Vec::new();
        let mut pages = HashSet::new();
        let mut params = json!({});
        loop {
            let page = self.request("tools/list", params, cancel)?;
            tools.extend(page["tools"].as_array().ok_or(PROTOCOL)?.iter().cloned());
            if tools.len() > 1000 {
                return Err(PROTOCOL.into());
            }
            let Some(next) = page.get("nextCursor") else {
                break;
            };
            let cursor = next
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 2048)
                .ok_or(PROTOCOL)?;
            if pages.len() >= 32 || !pages.insert(cursor.to_owned()) {
                return Err(PROTOCOL.into());
            }
            params = json!({"cursor": cursor});
        }
        self.listed = tools
            .iter()
            .filter(|v| {
                v["annotations"]["readOnlyHint"] == true
                    && v["annotations"]["destructiveHint"] != true
            })
            .filter_map(|v| v["name"].as_str().map(String::from))
            .collect();
        Ok(tools)
    }

    pub(crate) fn call(&mut self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        if !self.allowed.contains(name) || !self.listed.contains(name) || !args.is_object() {
            return Err(DENIED.into());
        }
        check_values(args, self.secret.as_deref(), None)?;
        self.request("tools/call", json!({"name":name,"arguments":args}), cancel)
    }
}

#[cfg(test)]
mod tls_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_embedded_credentials_and_non_dedicated_variables() {
        for url in [
            "http://example.org/mcp",
            "https://user:password@example.org/",
            "https://@example.org/",
            "https://example.org/mcp?access_token=test",
            "https://example.org/?%6bey=abc",
            "https://example.org/#private",
        ] {
            assert!(validate_url(url).is_err());
        }
        for name in [
            "PATH",
            "USERPROFILE",
            "MEETYAI_MCP_",
            "MEETYAI_MCP_X=y",
            "CODEX_TOKEN",
        ] {
            assert!(validate_secret_name(name).is_err());
        }
        let mut server = Server {
            kind: "https".into(),
            url: "https://example.org/mcp".into(),
            ..Default::default()
        };
        server.fingerprint = fingerprint(&server).unwrap();
        server.url.push_str("/other");
        assert!(matches!(connect(&server,&AtomicBool::new(false)),Err(e) if e==CHANGED));
        let expected = ExpectedReply {
            id: 4,
            method: "tools/call",
        };
        assert!(message(br#"{"jsonrpc":"2.0","result":{},"id":5}"#, expected).is_err());
        assert!(
            message(
                br#"{"jsonrpc":"2.0","error":{"message":"private"},"id":4}"#,
                expected
            )
            .is_err()
        );
        assert!(message(&vec![b' '; LIMIT + 1], expected).is_err());
        assert!(
            check_values(
                &json!({"content":[{"text":"synthetic-"},{"text":"only"}]}),
                Some("synthetic-only"),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn stdio_handshake_pagination_arguments_and_secret_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut server = Server {
            kind: "stdio".into(),
            name: "local".into(),
            path: program::fixture(dir.path()),
            args: vec!["mcp".into()],
            enabled: true,
            allowed_tools: vec!["lookup".into(), "write".into()],
            ..Default::default()
        };
        server.fingerprint = fingerprint(&server).unwrap();
        let mut client = connect(&server, &cancel).unwrap();
        assert!(client.call("lookup", &json!({}), &cancel).is_err());
        let tools = client.tools(&cancel).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1]["name"], "lookup");
        assert_eq!(
            client.call("write", &json!({}), &cancel).unwrap_err(),
            DENIED
        );
        assert_eq!(
            client.call("lookup", &json!({}), &cancel).unwrap()["content"][0]["type"],
            "text"
        );
        drop(client);
        server.secret_env = "MEETYAI_MCP_FIXTURE".into();
        let (fingerprint, binary) = binding(&server).unwrap();
        assert_ne!(server.fingerprint, fingerprint);
        assert!(matches!(connect(&server,&cancel),Err(e) if e==CHANGED));
        let secret = "synthetic-only";
        let process = program::Process::stdio(
            &server.path,
            &server.args,
            &binary,
            Some((&server.secret_env, secret)),
            &cancel,
        )
        .unwrap();
        let transport = Transport::Local {
            process,
            pending: Vec::new(),
        };
        let mut client =
            Client::initialize(transport, Some(secret.into()), &server, &cancel).unwrap();
        client.tools(&cancel).unwrap();
        client
            .call("lookup", &json!({"query":"env-check"}), &cancel)
            .unwrap();
        assert_eq!(
            client
                .call("lookup", &json!({"query":secret}), &cancel)
                .unwrap_err(),
            SECRET
        );
        assert_eq!(
            client
                .call("lookup", &json!({"query":"leak-check"}), &cancel)
                .unwrap_err(),
            SECRET
        );
        cancel.store(true, Ordering::Release);
        assert_eq!(
            client.call("lookup", &json!({}), &cancel).unwrap_err(),
            CANCELLED
        );
    }

    #[test]
    fn invalid_tool_parameters_return_only_a_safe_error_flag() {
        let cancel = AtomicBool::new(false);
        let response = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n",
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"private","data":{"query":"private"}}}"#
        )
        .parse()
        .unwrap();
        let expected = ExpectedReply {
            id: 1,
            method: "tools/call",
        };
        assert_eq!(
            read_http(response, expected, &cancel),
            Ok(json!({"isError":true}))
        );
    }

    #[test]
    fn only_well_formed_invalid_params_for_the_current_tool_call_are_recoverable() {
        let rejected = br#"{"jsonrpc":"2.0","id":2,"error":{"code":-32602,"message":"private"}}"#;
        let call = ExpectedReply {
            id: 2,
            method: "tools/call",
        };
        assert_eq!(message(rejected, call), Ok(Some(json!({"isError":true}))));
        for method in ["initialize", "tools/list"] {
            assert_eq!(
                message(rejected, ExpectedReply { method, ..call }).unwrap_err(),
                PROTOCOL
            );
        }
        for invalid in [
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32602,"message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"permission denied"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32602}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":"-32602","message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32602,"message":null}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","error":{"code":-32602,"message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"result":null,"error":{"code":-32602,"message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"code":-32602,"message":"private"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"id":2,"error":{"code":-32602,"message":"private"}}"#,
        ] {
            assert_eq!(message(invalid.as_bytes(), call).unwrap_err(), PROTOCOL);
        }
    }

    #[test]
    fn stream_ignores_notifications_and_requires_matching_bounded_reply() {
        let cancel = AtomicBool::new(false);
        let response:ureq::Response=concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n",
            ": ok\n\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n",
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\ndata: \"result\":{\"ok\":true}}\n\n"
        ).parse().unwrap();
        let expected = ExpectedReply {
            id: 1,
            method: "tools/list",
        };
        assert_eq!(
            read_http(response, expected, &cancel).unwrap(),
            json!({"ok":true})
        );
    }
}
