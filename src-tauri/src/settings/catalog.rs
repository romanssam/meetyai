use super::*;
use crate::codex::transport;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

const BAD_ARGS: &str =
    "Проверьте параметры инструмента. Допустимы только поля и типы из его схемы.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ToolInput {
    pub server_key: String,
    pub version: String,
    pub name: String,
    pub arguments: Value,
    pub origin: Option<i64>,
    pub confirmed_independent: Option<bool>,
}

fn safe_schema(schema: &Value) -> Option<Value> {
    let map = schema.as_object()?;
    if schema["type"] != "object"
        || map.keys().any(|k| {
            !matches!(
                k.as_str(),
                "$schema"
                    | "title"
                    | "description"
                    | "type"
                    | "properties"
                    | "additionalProperties"
                    | "required"
            )
        })
    {
        return None;
    }
    let mut fields = serde_json::Map::new();
    if let Some(properties) = map.get("properties") {
        for (key, value) in properties.as_object()? {
            if !identifier(key)
                || safety::credential_field(key)
                || fields.len() >= 40
                || matches!(key.as_str(), "__proto__" | "constructor" | "prototype")
            {
                return None;
            }
            if !matches!(
                value["type"].as_str()?,
                "string" | "integer" | "number" | "boolean"
            ) || value.as_object()?.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "type" | "title" | "description" | "default" | "enum"
                )
            }) {
                return None;
            }
            let mut spec = json!({"type":value["type"]});
            if let Some(values) = value.get("enum") {
                if values
                    .as_array()?
                    .iter()
                    .any(|v| v.is_object() || v.is_array())
                    || values.to_string().len() > 1024
                {
                    return None;
                }
                safety::check(&values.to_string()).ok()?;
                spec["enum"] = values.clone();
            }
            fields.insert(key.clone(), spec);
        }
    }
    if let Some(extra) = map.get("additionalProperties")
        && !extra.is_boolean()
    {
        return None;
    }
    let required = map.get("required").cloned().unwrap_or_else(|| json!([]));
    if required
        .as_array()?
        .iter()
        .any(|field| !field.as_str().is_some_and(|k| fields.contains_key(k)))
    {
        return None;
    }
    Some(
        json!({"type":"object","properties":fields,"required":required,"additionalProperties":false}),
    )
}

pub(crate) fn read_tools(raw: Vec<Value>, handbook: bool) -> Result<Vec<Tool>> {
    let mut tools = Vec::new();
    let mut keys = HashSet::new();
    for entry in raw {
        let Some(name) = entry["name"].as_str().filter(|name| identifier(name)) else {
            continue;
        };
        if !keys.insert(name.to_owned()) || keys.len() > 1000 {
            return Err(DENIED.into());
        }
        let hints = &entry["annotations"];
        if hints["destructiveHint"] == true
            || (hints["readOnlyHint"] != true && !(handbook && name == codex::TOOL))
        {
            continue;
        }
        let Some(input_schema) = safe_schema(&entry["inputSchema"]) else {
            continue;
        };
        tools.push(Tool {
            name: name.into(),
            input_schema,
        });
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    if tools.len() > 300 {
        return Err(DENIED.into());
    }
    Ok(tools)
}

fn validate_args(schema: &Value, args: &Value) -> Result<()> {
    let fields = args.as_object().ok_or(BAD_ARGS)?;
    if args.to_string().len() > 8192
        || schema["required"]
            .as_array()
            .ok_or(BAD_ARGS)?
            .iter()
            .any(|k| !k.as_str().is_some_and(|s| fields.contains_key(s)))
    {
        return Err(BAD_ARGS.into());
    }
    for (key, value) in fields {
        let field = &schema["properties"][key];
        let valid = match field["type"].as_str() {
            Some("string") => value
                .as_str()
                .is_some_and(|s| s.len() <= 2048 && !s.chars().any(char::is_control)),
            Some("integer") => value.is_i64() || value.is_u64(),
            Some("number") => value.is_number(),
            Some("boolean") => value.is_boolean(),
            _ => false,
        };
        if !valid
            || safety::credential_field(key)
            || field["enum"]
                .as_array()
                .is_some_and(|values| !values.contains(value))
        {
            return Err(BAD_ARGS.into());
        }
        safety::check(key)?;
        safety::check(value.as_str().unwrap_or_default())?;
    }
    Ok(())
}

enum Channel {
    Profile(Box<transport::Server>),
    Direct(Box<mcp::Client>),
}

pub(crate) struct Connection {
    channel: Channel,
    pub profile: Server,
}

impl Connection {
    fn open(source: &Server, cancel: &AtomicBool) -> Result<Self> {
        let (channel, mut profile) = if source.kind == "codex" {
            let (app, found) = transport::Server::connect(source, cancel)?;
            (Channel::Profile(Box::new(app)), found)
        } else {
            let mut client = mcp::connect(source, cancel)?;
            let tools = read_tools(client.tools(cancel)?, false)?;
            (
                Channel::Direct(Box::new(client)),
                Server {
                    tools,
                    ..source.clone()
                },
            )
        };
        profile.version.clone_from(&source.version);
        profile.allowed_tools = source
            .allowed_tools
            .iter()
            .filter(|name| profile.tools.iter().any(|t| &t.name == *name))
            .cloned()
            .collect();
        profile.enabled = source.enabled;
        Ok(Self { channel, profile })
    }

    pub fn check(source: &Server, cancel: &AtomicBool) -> Result<Server> {
        let profile = Self::open(source, cancel)?.profile;
        if profile.tools.is_empty() {
            return Err(
                "Нет доступных инструментов с поддерживаемой схемой и признаком чтения.".into(),
            );
        }
        remember(profile.receipt())?;
        Ok(profile)
    }

    pub fn verified(db: &KnowledgeBase, source: &Server, cancel: &AtomicBool) -> Result<Self> {
        let data = Self::open(source, cancel).and_then(|current| {
            if current.profile.receipt() != source.receipt() {
                return Err(CHANGED.into());
            }
            Ok(current)
        });
        if data.is_err() {
            revoke(source)?;
        }
        let grants = if data.is_ok() {
            source
                .allowed_tools
                .iter()
                .map(|n| source.grant(n))
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![]
        };
        mark_verified(&source.key, grants)?;
        apply_permissions(db)?;
        data
    }

    pub fn validate(
        &self,
        db: &KnowledgeBase,
        grant: &ToolGrant,
        manual: Option<&ToolInput>,
    ) -> Result<()> {
        if &self.profile.grant(&grant.tool)? != grant {
            return Err(CHANGED.into());
        }
        let tool = self
            .profile
            .tools
            .iter()
            .find(|t| t.name == grant.tool)
            .ok_or(DENIED)?;
        if let Some(call) = manual {
            if call.version != grant.version
                || call.server_key != grant.server_key
                || call.name != grant.tool
            {
                return Err(CHANGED.into());
            }
            if call.origin.is_some() || !call.confirmed_independent.unwrap_or(false) {
                validate_strings(db, &call.arguments, call.origin, &[])?;
            }
            validate_args(&tool.input_schema, &call.arguments)
        } else {
            validate_args(&tool.input_schema, &json!({}))
        }
    }

    pub fn invoke(
        &mut self,
        db: &KnowledgeBase,
        grant: &ToolGrant,
        manual: Option<&ToolInput>,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        self.validate(db, grant, manual)?;
        if cancel.load(Ordering::Acquire) {
            return Err("Запрос отменён".into());
        }
        let empty = json!({});
        let args = manual.map(|c| &c.arguments).unwrap_or(&empty);
        let result = require_current(db, grant).and_then(|_| match &mut self.channel {
            Channel::Profile(app) => app.invoke(&self.profile, &grant.tool, args, cancel),
            Channel::Direct(client) => {
                let reply = client.call(&grant.tool, args, cancel)?;
                if read_tools(client.tools(cancel)?, false)? != self.profile.tools {
                    return Err(CHANGED.into());
                }
                Ok(reply)
            }
        });
        if cancel.load(Ordering::Acquire) {
            return Err("Запрос отменён".into());
        }
        accept_response(db, &self.profile, grant, result)
    }
}

fn require_current(db: &KnowledgeBase, grant: &ToolGrant) -> Result<()> {
    if !VERIFIED.lock().map_err(|_| CHANGED)?.contains(grant)
        || !load(db)?.servers.iter().any(|server| {
            server.key == grant.server_key && server.grant(&grant.tool).as_ref() == Ok(grant)
        })
    {
        return Err(DENIED.into());
    }
    Ok(())
}

fn accept_response(
    db: &KnowledgeBase,
    profile: &Server,
    grant: &ToolGrant,
    result: Result<Value>,
) -> Result<Value> {
    let checked = result.and_then(|reply| require_current(db, grant).map(|_| reply));
    if checked.is_err() {
        revoke(profile)?;
    }
    apply_permissions(db)?;
    let reply = checked.map_err(|error| match error.as_str() {
        mcp::HTTP | program::TIMEOUT | transport::TIMEOUT | transport::CLOSED => {
            meetyai::knowledge::MCP_CONNECTION_ERROR.to_owned()
        }
        _ => error,
    })?;
    if reply["isError"] == true {
        return Err("Инструмент MCP сообщил об ошибке выполнения.".into());
    }
    if !reply["content"].is_array() {
        return Err("Сервер MCP не вернул доступный текст.".into());
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_call_or_revoked_grant_cannot_publish_tool_output() {
        let _serial = PERMISSIONS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let mut db = KnowledgeBase::open(dir.path().join("db"), "qa").unwrap();
        let source = Server {
            key: "codex-sample".into(),
            name: "sample".into(),
            kind: "codex".into(),
            fingerprint: "registered".into(),
            enabled: true,
            allowed_tools: vec!["lookup".into()],
            tools: vec![Tool {
                name: "lookup".into(),
                input_schema: json!({"type":"object"}),
            }],
            ..Default::default()
        };
        remember(source.receipt()).unwrap();
        let mut settings = Settings {
            servers: vec![source],
            ..Default::default()
        };
        settings.save(&db, &Settings::default()).unwrap();
        let profile = &settings.servers[0];
        let grant = profile.grant("lookup").unwrap();
        let reply = json!({"content":[{"type":"text","text":"Sample"}]});
        assert_eq!(
            accept_response(&db, profile, &grant, Ok(reply.clone())).unwrap(),
            reply
        );
        let error = json!({"isError":true,"content":[{"type":"text","text":"private-error"}]});
        let safe = accept_response(&db, profile, &grant, Ok(error)).unwrap_err();
        assert!(!safe.contains("private-error"));
        assert!(require_current(&db, &grant).is_ok());
        for cause in [transport::TIMEOUT, program::TIMEOUT, mcp::HTTP, DENIED] {
            use meetyai::knowledge::{Attempt, MCP_CONNECTION_ERROR, WorkStep};
            let key = db.create_meeting("Test", None).unwrap();
            let id = db.begin_turn(&key, "Test", None).unwrap();
            db.bind_attempt(
                &key,
                id,
                &Attempt {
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
            db.write_step(&key, id, &mut WorkStep::handbook()).unwrap();
            let fault = accept_response(&db, profile, &grant, Err(cause.into())).unwrap_err();
            assert!(db.check_turn(&key, id).is_err());
            db.finish_turn(&key, id, "error", Some(&fault)).unwrap();
            let message = db.messages(&key).unwrap().pop().unwrap();
            assert_eq!(message.status, "restricted");
            assert!(message.steps.is_empty() && message.text.is_empty());
            assert_eq!(
                message.error.as_deref(),
                (cause != DENIED).then_some(MCP_CONNECTION_ERROR)
            );
            mark_verified(&profile.key, vec![grant.clone()]).unwrap();
            apply_permissions(&db).unwrap();
            if cause != DENIED {
                let restored = db.messages(&key).unwrap().pop().unwrap();
                assert_eq!(restored.status, "error");
                assert_eq!(restored.steps[0].status, "error");
            }
        }
        assert!(accept_response(&db, profile, &grant, Err(DENIED.into())).is_err());
        assert!(!VERIFIED.lock().unwrap().contains(&grant));
        assert!(accept_response(&db, profile, &grant, Ok(reply.clone())).is_err());
        mark_verified(&profile.key, vec![grant.clone()]).unwrap();
        let mut disabled = settings.clone();
        disabled.servers[0].enabled = false;
        disabled.save(&db, &settings).unwrap();
        assert!(accept_response(&db, profile, &grant, Ok(reply)).is_err());
    }
    #[test]
    fn credential_fields_never_reach_the_catalog_or_tool_call() {
        for key in [
            "token",
            "passphrase",
            "authToken",
            "privateKey",
            "api.key",
            "session_cookie",
        ] {
            let schema = json!({"type":"object","required":[],"properties":{
                (key):{"type":"string","enum":["qa-private-value"]}
            }});
            let item =
                json!({"name":"lookup","annotations":{"readOnlyHint":true},"inputSchema":schema});
            for handbook in [false, true] {
                assert!(
                    read_tools(vec![item.clone()], handbook).unwrap().is_empty(),
                    "{key}"
                );
            }
            assert!(validate_args(&schema, &json!({(key):"qa-private-value"})).is_err());
        }
    }
    #[test]
    fn only_declared_read_tools_with_supported_arguments() {
        let item = json!({"name":"lookup","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}}});
        let tools = read_tools(vec![item.clone()], false).unwrap();
        let schema = &tools[0].input_schema;
        validate_args(schema, &json!({"id":2})).unwrap();
        for invalid in [
            json!({}),
            json!({"id":"2"}),
            json!({"id":3,"extra":"hidden"}),
        ] {
            assert!(validate_args(schema, &invalid).is_err())
        }
        for hints in [
            json!({}),
            json!({"readOnlyHint":true,"destructiveHint":true}),
        ] {
            let mut unsafe_item = item.clone();
            unsafe_item["annotations"] = hints;
            assert!(read_tools(vec![unsafe_item], false).unwrap().is_empty())
        }
    }
}
