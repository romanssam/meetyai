use std::collections::HashSet;

use rusqlite::{Row, types::Type};
use serde::{Deserialize, Serialize};
use url::Url;

use super::super::{KnowledgeBase, Result, chat, import, safety};

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preparation {
    pub goal: String,
    pub description: String,
    pub agenda: String,
    pub questions: String,
    pub links: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u8,
    #[serde(flatten)]
    content: Preparation,
}

const INVALID_URL: &str = "Укажите веб-ссылку http или https без логина и пароля.";
const PRIVATE: &str = "Подготовка содержит конфиденциальные данные. Удалите их перед отправкой.";

pub fn web_link(link: &str) -> Result<Url> {
    let url = Url::parse(link).map_err(|_| INVALID_URL)?;
    if link.contains(|c: char| c.is_control() || c.is_whitespace() || c == '\\')
        || !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || !link.split_once("://").is_some_and(|(_, s)| {
            s.split(['/', '?', '#'])
                .next()
                .is_some_and(|host| !host.is_empty() && !host.contains('@'))
        })
        || percent_encoding::percent_decode_str(link).any(|b| b.is_ascii_control())
    {
        return Err(INVALID_URL.into());
    }
    Ok(url)
}

pub(super) fn safe_text(value: &str) -> Result<()> {
    let mut current = std::borrow::Cow::Borrowed(value);
    for _ in 0..4 {
        safety::check(&current).map_err(|_| PRIVATE)?;
        for word in current.split_whitespace().filter(|s| s.contains("://")) {
            if !import::public_link(word) {
                return Err(PRIVATE.into());
            }
        }
        let decoded = percent_encoding::percent_decode_str(&current).decode_utf8_lossy();
        if decoded == current {
            return Ok(());
        }
        current = std::borrow::Cow::Owned(decoded.into_owned());
    }
    Err(PRIVATE.into())
}

impl Preparation {
    pub(in crate::knowledge) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let Some(data) = row.get::<_, Option<String>>("preparation")? else {
            return Ok(Self::default());
        };
        let stored: Stored = serde_json::from_str(&data).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(err))
        })?;
        if stored.version != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(stored.content)
    }

    pub(super) fn fields(&self) -> impl Iterator<Item = &str> {
        [&self.goal, &self.description, &self.agenda, &self.questions]
            .into_iter()
            .chain(&self.links)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(super) fn clean(&self) -> Self {
        let mut unique = HashSet::new();
        let links = self
            .links
            .iter()
            .map(|link| link.trim())
            .filter(|s| !s.is_empty() && unique.insert(*s))
            .map(str::to_owned)
            .collect();
        Self {
            links,
            ..self.clone()
        }
    }

    pub(super) fn encode(self, call: Option<&str>) -> Result<String> {
        self.validate(call)?;
        Ok(serde_json::to_string(&Stored {
            version: 1,
            content: self,
        })?)
    }

    fn validate(&self, call: Option<&str>) -> Result<()> {
        if self.fields().map(str::len).sum::<usize>() > 32768 {
            return Err(
                "Подготовка превышает 32 768 байт. Сократите текст или список ссылок.".into(),
            );
        }
        for field in self.fields() {
            if call.is_some_and(|url| !url.is_empty() && field.contains(url)) {
                return Err("Уберите ссылку на созвон из подготовки.".into());
            }
            safe_text(field)?;
        }
        for link in &self.links {
            web_link(link)?;
            if !import::public_link(link) {
                return Err(PRIVATE.into());
            }
        }
        Ok(())
    }

    fn prompt(&self, goal: String) -> String {
        let mut lines = Vec::new();
        if !goal.trim().is_empty() {
            lines.push(goal);
        }
        for (title, field) in [
            ("Цель", &self.goal),
            ("Описание", &self.description),
            ("Повестка", &self.agenda),
            ("Вопросы", &self.questions),
        ] {
            if !field.trim().is_empty() {
                lines.push(format!("{title}\n{field}"));
            }
        }
        if !self.links.is_empty() {
            lines.push(format!("Документы\n{}", self.links.join("\n")));
        }
        lines.join("\n\n")
    }
}

impl KnowledgeBase {
    pub(in crate::knowledge) fn turn_preparation(&self, id: i64) -> Result<String> {
        let (legacy, prep, call): (String, Preparation, Option<String>) = self.conn.query_row(
            "SELECT CASE WHEN linked_id IS NULL AND NOT legacy_mixed THEN goal ELSE '' END,
                    preparation,call_url
             FROM meetings WHERE id=?1 AND workspace=?2 AND phase<>'planned'",
            (id, &self.workspace),
            |row| Ok((row.get(0)?, Preparation::read(row)?, row.get(2)?)),
        )?;
        prep.validate(call.as_deref())?;
        if !legacy.trim().is_empty() {
            safe_text(&legacy)?;
        }
        Ok(prep.prompt(legacy))
    }

    pub fn validate_preparation(&self, key: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let id = chat::meeting_id(&tx, &self.workspace, key)?;
        self.turn_preparation(id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn meeting_link(
        &self,
        key: &str,
        expected_revision: i64,
        document_index: Option<usize>,
    ) -> Result<String> {
        let tx = self.conn.unchecked_transaction()?;
        self.item(key)?.timing.expect(expected_revision)?;
        let (prep, call): (Preparation, Option<String>) = tx.query_row(
            "SELECT preparation,call_url FROM meetings WHERE workspace=?1 AND key=?2",
            (&self.workspace, key),
            |row| Ok((Preparation::read(row)?, row.get(1)?)),
        )?;
        let link = match document_index {
            None => call.as_deref().ok_or("У встречи нет ссылки на созвон.")?,
            Some(index) => {
                prep.validate(call.as_deref())?;
                prep.links
                    .get(index)
                    .ok_or("Ссылка на материал недоступна.")?
            }
        };
        let url = web_link(link)?;
        tx.commit()?;
        Ok(url.to_string())
    }
}
