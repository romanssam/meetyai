mod preparation;
mod write;

use jiff::{Timestamp, Zoned, tz::TimeZone};
use rusqlite::{OptionalExtension, Params, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{KnowledgeBase, MeetingCard, Result};
pub use preparation::{Preparation, web_link};
pub use write::{Addition, CalendarInput, CardInput, CreateInput, CreateIntent};

const CONFLICT: &str = "Встреча изменилась. Обновите карточку и повторите действие.";
const MISSING: &str = "Встреча удалена или недоступна.";
const ITEM: &str = "SELECT key,name,phase,placement,revision,color,plan_start_ms,plan_end_ms,
    started_ms,finished_ms,zone FROM meetings WHERE workspace=?1";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Planned,
    Chat,
    Active,
    Finished,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    Timed,
    None,
    Undated,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Blue,
    Lilac,
    Mint,
    Peach,
    Rose,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeleteIntent {
    Plan,
    Chat,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timing {
    pub phase: Phase,
    pub placement: Placement,
    pub revision: i64,
    pub color: Color,
    pub plan_start_ms: Option<i64>,
    pub plan_end_ms: Option<i64>,
    pub started_ms: Option<i64>,
    pub finished_ms: Option<i64>,
    pub zone: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CalendarItem {
    pub key: String,
    pub name: String,
    #[serde(flatten)]
    pub timing: Timing,
}

#[derive(Debug, Serialize)]
pub struct RelatedMeeting {
    pub key: String,
    pub name: String,
    pub phase: Phase,
}

#[derive(Debug, Serialize)]
pub struct CalendarDetail {
    #[serde(flatten)]
    pub card: MeetingCard,
    pub related: Vec<RelatedMeeting>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Slot {
    pub plan_start_ms: i64,
    pub plan_end_ms: i64,
    pub zone: String,
    pub start_local: String,
    pub end_local: String,
}

fn check_zone(zone: &str) -> Result<()> {
    if zone.len() > 128 || TimeZone::get(zone).is_err() {
        return Err("Неизвестный часовой пояс.".into());
    }
    Ok(())
}

impl Slot {
    fn validate(&self) -> Result<()> {
        check_zone(&self.zone)?;
        if self.plan_start_ms >= self.plan_end_ms {
            return Err("Конец встречи должен быть позже начала.".into());
        }
        for (local, ms) in [
            (&self.start_local, self.plan_start_ms),
            (&self.end_local, self.plan_end_ms),
        ] {
            if local.len() > 40
                || !local.get(16..).is_some_and(|s| s.contains(['+', '-']))
                || local.contains(['[', ']'])
                || local.get(17..19) == Some("60")
            {
                return Err("Укажите местное время и смещение часового пояса.".into());
            }
            let value = format!("{local}[{}]", self.zone)
                .parse::<Zoned>()
                .map_err(|_| "Время не существует или смещение не соответствует часовому поясу.")?;
            if value.timestamp().as_nanosecond() != i128::from(ms) * 1_000_000 {
                return Err("Местное время не соответствует выбранному интервалу.".into());
            }
        }
        Ok(())
    }
}

fn field<T: serde::de::DeserializeOwned>(row: &Row<'_>, name: &str) -> rusqlite::Result<T> {
    let value = row.get_ref(name)?.as_str()?;
    T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(value))
        .map_err(|_| rusqlite::Error::InvalidColumnName(name.into()))
}

impl Timing {
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            phase: field(row, "phase")?,
            placement: field(row, "placement")?,
            revision: row.get("revision")?,
            color: field(row, "color")?,
            plan_start_ms: row.get("plan_start_ms")?,
            plan_end_ms: row.get("plan_end_ms")?,
            started_ms: row.get("started_ms")?,
            finished_ms: row.get("finished_ms")?,
            zone: row.get("zone")?,
        })
    }

    fn expect(&self, revision: i64) -> Result<()> {
        if self.revision != revision {
            return Err(CONFLICT.into());
        }
        Ok(())
    }
}

impl CalendarItem {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: row.get("key")?,
            name: row.get("name")?,
            timing: Timing::read(row)?,
        })
    }
}

impl KnowledgeBase {
    fn items(&self, sql: &str, params: impl Params) -> Result<Vec<CalendarItem>> {
        Ok(self
            .conn
            .prepare(sql)?
            .query_map(params, CalendarItem::read)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn calendar_range(&self, from: i64, to: i64) -> Result<Vec<CalendarItem>> {
        if from >= to
            || Timestamp::from_millisecond(from).is_err()
            || Timestamp::from_millisecond(to).is_err()
        {
            return Err("Неверный диапазон календаря.".into());
        }
        self.items(
            &format!(
                "SELECT * FROM (
                {ITEM} AND plan_start_ms<?3 AND plan_end_ms>?2
                UNION ALL
                {ITEM} AND placement='timed' AND plan_start_ms IS NULL AND started_ms<?3
                  AND (finished_ms>?2 OR (finished_ms IS NULL AND started_ms>=?2))
             ) ORDER BY coalesce(plan_start_ms,started_ms),key"
            ),
            (&self.workspace, from, to),
        )
    }

    pub fn upcoming(&self) -> Result<Vec<CalendarItem>> {
        self.items(
            &format!(
                "{ITEM} AND phase='planned' AND plan_end_ms>?2 ORDER BY plan_start_ms,id LIMIT 3"
            ),
            (&self.workspace, Timestamp::now().as_millisecond()),
        )
    }

    pub fn unfinished(&self, offset: u32, limit: u32) -> Result<Vec<CalendarItem>> {
        self.items(
            &format!(
                "{ITEM} AND phase='active' ORDER BY started_ms DESC,id DESC LIMIT ?2 OFFSET ?3"
            ),
            (&self.workspace, limit.min(200), offset),
        )
    }

    pub fn undated(&self, offset: u32, limit: u32) -> Result<Vec<CalendarItem>> {
        self.items(
            &format!("{ITEM} AND placement='undated' ORDER BY id DESC LIMIT ?2 OFFSET ?3"),
            (&self.workspace, limit.min(200), offset),
        )
    }

    pub fn calendar_detail(&self, key: &str) -> Result<CalendarDetail> {
        let tx = self.conn.unchecked_transaction()?;
        let detail = self.read_calendar(&tx, key)?;
        tx.commit()?;
        Ok(detail)
    }

    fn read_calendar(&self, tx: &Transaction<'_>, key: &str) -> Result<CalendarDetail> {
        let (id, card) = self.read_card(tx, key, true)?;
        let related = tx
            .prepare(
                "SELECT key,name,phase FROM meetings
                      WHERE workspace=?1 AND linked_id=?2 ORDER BY id DESC",
            )?
            .query_map((&self.workspace, id), |row| {
                Ok(RelatedMeeting {
                    key: row.get(0)?,
                    name: row.get(1)?,
                    phase: field(row, "phase")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(CalendarDetail { card, related })
    }

    fn item(&self, key: &str) -> Result<CalendarItem> {
        Ok(self
            .conn
            .query_row(
                &format!("{ITEM} AND key=?2"),
                (&self.workspace, key),
                CalendarItem::read,
            )
            .optional()?
            .ok_or(MISSING)?)
    }

    fn change(
        &self,
        key: &str,
        update: impl FnOnce(&Transaction<'_>, &Timing) -> Result<()>,
    ) -> Result<CalendarItem> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        update(&tx, &self.item(key)?.timing)?;
        let item = self.item(key)?;
        tx.commit()?;
        Ok(item)
    }

    pub fn reschedule(
        &self,
        key: &str,
        expected_revision: i64,
        slot: &Slot,
    ) -> Result<CalendarItem> {
        self.change(key, |tx, current| {
            current.expect(expected_revision)?;
            self.set_slot(tx, key, slot)
        })
    }

    fn set_slot(&self, tx: &Transaction<'_>, key: &str, slot: &Slot) -> Result<()> {
        slot.validate()?;
        tx.execute(
            "UPDATE meetings SET placement='timed',plan_start_ms=?3,plan_end_ms=?4,zone=?5
             WHERE workspace=?1 AND key=?2",
            params![
                self.workspace,
                key,
                slot.plan_start_ms,
                slot.plan_end_ms,
                slot.zone
            ],
        )?;
        Ok(())
    }

    pub fn unschedule(&self, key: &str, expected_revision: i64) -> Result<CalendarItem> {
        self.change(key, |tx, current| {
            current.expect(expected_revision)?;
            if current.phase == Phase::Planned || current.placement != Placement::Timed {
                return Err("Снять дату можно только у чата в расписании.".into());
            }
            tx.execute(
                "UPDATE meetings SET placement='undated',plan_start_ms=NULL,plan_end_ms=NULL,
                zone=CASE WHEN started_ms IS NOT NULL THEN zone END WHERE workspace=?1 AND key=?2",
                (&self.workspace, key),
            )?;
            Ok(())
        })
    }

    pub fn activate(&self, key: &str, expected_revision: i64, zone: &str) -> Result<CalendarItem> {
        self.change(key, |tx, current| {
            match current.phase {
                Phase::Active => return Ok(()),
                Phase::Finished => return Err("Встреча уже завершена. Откройте её чат.".into()),
                _ => current.expect(expected_revision)?,
            }
            check_zone(zone)?;
            tx.execute(
                "UPDATE meetings SET phase='active',placement='timed',started_ms=?3,
                opened_ms=CASE WHEN phase='planned' THEN ?3 ELSE opened_ms END,
                zone=CASE WHEN plan_start_ms IS NULL THEN ?4 ELSE zone END
                WHERE workspace=?1 AND key=?2",
                (
                    &self.workspace,
                    key,
                    Timestamp::now().as_millisecond(),
                    zone,
                ),
            )?;
            Ok(())
        })
    }

    pub fn finish(&self, key: &str, expected_revision: i64) -> Result<CalendarItem> {
        self.change(key, |tx, current| {
            if current.phase == Phase::Finished {
                return Ok(());
            }
            current.expect(expected_revision)?;
            let start = current.started_ms.ok_or("Встреча ещё не начата.")?;
            let now = Timestamp::now().as_millisecond();
            if now <= start {
                return Err("Время окончания не позже начала. Проверьте системные часы.".into());
            }
            tx.execute(
                "UPDATE meetings SET phase='finished',finished_ms=?3
                 WHERE workspace=?1 AND key=?2",
                (&self.workspace, key, now),
            )?;
            Ok(())
        })
    }

    pub fn validate_delete(
        &self,
        key: &str,
        expected_revision: i64,
        phase: Phase,
        intent: DeleteIntent,
    ) -> Result<()> {
        let current = self.item(key)?.timing;
        current.expect(expected_revision)?;
        if phase != current.phase || (intent == DeleteIntent::Plan) != (phase == Phase::Planned) {
            return Err(CONFLICT.into());
        }
        Ok(())
    }

    pub fn delete_confirmed(
        &self,
        key: &str,
        expected_revision: i64,
        phase: Phase,
        intent: DeleteIntent,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        self.validate_delete(key, expected_revision, phase, intent)?;
        let changed = tx.execute(
            "DELETE FROM meetings WHERE workspace=?1 AND key=?2 AND revision=?3 AND phase=?4",
            (
                &self.workspace,
                key,
                expected_revision,
                serde_json::to_value(phase)?.as_str(),
            ),
        )?;
        if changed != 1 {
            return Err(CONFLICT.into());
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_meeting(&self, key: &str) -> Result<()> {
        let current = self.item(key)?.timing;
        self.delete_confirmed(key, current.revision, current.phase, DeleteIntent::Chat)
    }
}
