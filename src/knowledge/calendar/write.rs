use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::super::{
    EntryKind, KnowledgeBase, MeetingCard, MeetingContext, MeetingEntry, Result, chat, groups,
};
use super::{CalendarDetail, Color, Phase, Preparation, Slot, check_zone, preparation};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Addition {
    pub kind: String,
    pub key: String,
    pub text: String,
    pub anchor_source: Option<String>,
    pub time_ms: Option<i64>,
    pub origin: Option<i64>,
    pub confirmed_independent: Option<bool>,
}

impl Addition {
    pub fn entry(&self) -> Result<MeetingEntry> {
        Ok(MeetingEntry {
            kind: match self.kind.as_str() {
                "note" => EntryKind::Note,
                "text" => EntryKind::Text,
                _ => return Err("Неизвестный тип материала.".into()),
            },
            key: self.key.clone(),
            text: self.text.clone(),
            anchor_source: self.anchor_source.clone(),
            time_ms: self.time_ms,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardInput {
    pub name: String,
    pub group_key: Option<String>,
    pub context: Option<String>,
    pub linked_key: Option<String>,
    pub preparation: Preparation,
    pub call_url: Option<String>,
    pub color: Color,
    pub confirmed_values: Vec<String>,
    pub entries: Vec<Addition>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CreateIntent {
    Chat,
    Start,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateInput {
    #[serde(flatten)]
    pub card: CardInput,
    pub intent: CreateIntent,
    pub request_id: String,
    pub zone: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CalendarInput {
    #[serde(flatten)]
    pub card: CardInput,
    pub key: Option<String>,
    pub expected_revision: Option<i64>,
    pub request_id: Option<String>,
    pub slot: Option<Slot>,
}

enum NewMeeting<'a> {
    Quick(&'a CreateInput),
    Plan(&'a CalendarInput),
}

impl KnowledgeBase {
    pub fn create_quick(&self, input: &CreateInput) -> Result<String> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let key = self.create_once(&tx, NewMeeting::Quick(input))?;
        tx.commit()?;
        Ok(key)
    }

    pub fn save_calendar(&self, input: &CalendarInput) -> Result<CalendarDetail> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let key = match (&input.key, input.expected_revision, &input.request_id) {
            (None, None, Some(_)) => self.create_once(&tx, NewMeeting::Plan(input))?,
            (Some(key), Some(revision), None) => {
                let (mid, current) = self.read_card(&tx, key, true)?;
                current.timing.expect(revision)?;
                self.update_calendar(&tx, mid, &current, input)?;
                key.clone()
            }
            _ => return Err("Не удалось определить встречу и версию карточки.".into()),
        };
        let saved = self.read_calendar(&tx, &key)?;
        tx.commit()?;
        Ok(saved)
    }

    fn create_once(&self, tx: &Transaction<'_>, new: NewMeeting<'_>) -> Result<String> {
        let (request, body, card) = match new {
            NewMeeting::Quick(input) => {
                (&input.request_id, serde_json::to_vec(input)?, &input.card)
            }
            NewMeeting::Plan(input) => (
                input
                    .request_id
                    .as_ref()
                    .ok_or("Нет идентификатора создания.")?,
                serde_json::to_vec(input)?,
                &input.card,
            ),
        };
        let id = Uuid::parse_str(request).map_err(|_| "Неверный идентификатор создания.")?;
        if id.is_nil() || request.len() != 36 {
            return Err("Неверный идентификатор создания.".into());
        }
        let id = id.hyphenated().to_string();
        let hash = Sha256::digest(body);
        if tx
            .prepare(
                "SELECT 1 FROM retired_create_ids WHERE workspace=?1 AND create_request_id=?2",
            )?
            .exists((&self.workspace, &id))?
        {
            return Err("Встреча удалена. Создайте новую встречу.".into());
        }
        let existing = tx
            .query_row(
                "SELECT key,create_fingerprint=?3 FROM meetings
             WHERE workspace=?1 AND create_request_id=?2",
                (&self.workspace, &id, hash.as_slice()),
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()?;
        if let Some((key, same)) = existing {
            if same {
                return Ok(key);
            }
            return Err("С этим идентификатором уже создана другая встреча.".into());
        }
        let key: String =
            tx.query_one("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
        let binding = card
            .linked_key
            .as_deref()
            .map_or(MeetingContext::Text(""), MeetingContext::Chat);
        let mid = self.insert_card(
            tx,
            &key,
            card.context.as_deref(),
            Some(card.name.trim()),
            card.group_key.as_deref(),
            Some(binding),
        )?;
        let now = Timestamp::now().as_millisecond();
        let (phase, placement, start, opened, slot, zone) = match new {
            NewMeeting::Quick(input) => {
                check_zone(&input.zone)?;
                match input.intent {
                    CreateIntent::Chat => ("chat", "none", None, Some(now), None, None),
                    CreateIntent::Start => (
                        "active",
                        "timed",
                        Some(now),
                        Some(now),
                        None,
                        Some(&input.zone),
                    ),
                }
            }
            NewMeeting::Plan(input) => {
                let slot = input.slot.as_ref().ok_or("Укажите время встречи.")?;
                slot.validate()?;
                ("planned", "timed", None, None, Some(slot), Some(&slot.zone))
            }
        };
        tx.execute(
            "UPDATE meetings SET create_request_id=?2,create_fingerprint=?3,
            phase=?4,placement=?5,started_ms=?6,opened_ms=?7,plan_start_ms=?8,plan_end_ms=?9,zone=?10
            WHERE id=?1",
            params![
                mid, id, hash.as_slice(), phase, placement, start, opened,
                slot.map(|s|s.plan_start_ms), slot.map(|s|s.plan_end_ms), zone
            ],
        )?;
        self.write_fields(tx, mid, &key, None, card)?;
        Ok(key)
    }

    fn update_calendar(
        &self,
        tx: &Transaction<'_>,
        mid: i64,
        current: &MeetingCard,
        input: &CalendarInput,
    ) -> Result<()> {
        let card = &input.card;
        if card.context != current.context_key || card.linked_key != current.linked_key {
            if current.timing.phase != Phase::Planned {
                return Err(
                    "После открытия чата нельзя заменить предыдущий чат или набор знаний.".into(),
                );
            }
            if card.context != current.context_key {
                tx.execute("DELETE FROM meeting_sources WHERE meeting_id=?1", [mid])?;
                let name = if let Some(context) = &card.context {
                    let (id, name): (i64, String) = tx
                        .query_row(
                            "SELECT id,name FROM contexts WHERE workspace=?1 AND key=?2",
                            (&self.workspace, context),
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()?
                        .ok_or("Набор знаний недоступен.")?;
                    self.snapshot_sources(tx, mid, id)?;
                    Some(name)
                } else {
                    None
                };
                tx.execute(
                    "UPDATE meetings SET context_key=?2,context_name=?3 WHERE id=?1",
                    (mid, &card.context, name),
                )?;
            }
            if card.linked_key != current.linked_key {
                let linked = card
                    .linked_key
                    .as_deref()
                    .map(|key| chat::meeting_id(tx, &self.workspace, key))
                    .transpose()?;
                tx.execute(
                    "UPDATE meetings SET linked_id=?2 WHERE id=?1",
                    (mid, linked),
                )?;
            }
        }
        if card.group_key != current.group_key {
            let group = groups::group_id(tx, &self.workspace, card.group_key.as_deref())?;
            tx.execute("UPDATE meetings SET group_id=?2 WHERE id=?1", (mid, group))?;
        }
        if let Some(slot) = &input.slot {
            self.set_slot(tx, &current.key, slot)?;
        } else if current.timing.plan_start_ms.is_some() {
            return Err(
                "Укажите интервал. Чтобы снять дату, используйте действие «Убрать из расписания»."
                    .into(),
            );
        }
        self.write_fields(tx, mid, &current.key, Some(current), card)
    }

    fn write_fields(
        &self,
        tx: &Transaction<'_>,
        mid: i64,
        key: &str,
        current: Option<&MeetingCard>,
        card: &CardInput,
    ) -> Result<()> {
        let name = card.name.trim();
        if name.is_empty() || name.chars().count() > 150 {
            return Err("Введите название встречи длиной от 1 до 150 символов.".into());
        }
        let call = card
            .call_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(link) = call {
            preparation::web_link(link)?;
        }
        let prep = card.preparation.clean();
        let fields = prep
            .fields()
            .filter(|value| current.is_none_or(|c| !c.preparation.fields().any(|f| f == *value)))
            .filter(|value| !card.confirmed_values.iter().any(|v| v == value))
            .collect::<Vec<_>>();
        self.validate_preparation_changes(mid, &fields)?;
        let shared = std::iter::once(name)
            .chain(call)
            .filter(|value| {
                current.is_none_or(|c| *value != c.name && Some(*value) != c.call_url.as_deref())
            })
            .filter(|value| !card.confirmed_values.iter().any(|v| v == value))
            .collect::<Vec<_>>();
        self.validate_shared(&shared, None, false)?;
        let encoded = prep.encode(call)?;
        for addition in &card.entries {
            let entry = addition.entry()?;
            if call.is_some_and(|url| entry.text.contains(url)) {
                return Err("Уберите ссылку на созвон из заметки или материала.".into());
            }
            preparation::safe_text(&entry.text)?;
            self.write_entries(
                tx,
                (key, mid),
                &[entry],
                addition.origin,
                addition.confirmed_independent.unwrap_or_default(),
            )?;
        }
        tx.execute(
            "UPDATE meetings SET name=?2,color=?3,preparation=?4,call_url=?5 WHERE id=?1",
            (
                mid,
                name,
                serde_json::to_value(card.color)?.as_str(),
                encoded,
                call,
            ),
        )?;
        Ok(())
    }
}
