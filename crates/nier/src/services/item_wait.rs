use crate::AppState;
use crate::db::items::{self as iq, ItemRow};
use crate::db::{item_links as lq, item_wake as wq, now_ms, topics as tq};
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::item::WaitView;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_AHEAD_MS: i64 = 731 * 24 * 3600 * 1000;
const DATE_HELP: &str = "not_before must be YYYY-MM-DD, YYYY-MM-DD HH:MM or an RFC 3339 time with an offset";

/// A date as written: in the machine's local time, or carrying its own offset.
#[derive(Debug, PartialEq, Eq)]
pub enum When {
    Local(String),
    Zoned(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WaitIn {
    pub not_before: Option<Option<String>>,
    pub after_item: Option<Option<i64>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wait {
    pub not_before: Option<i64>,
    pub after: Vec<i64>,
}

impl Wait {
    pub fn of(item: &ItemRow) -> Self {
        Wait { not_before: item.not_before, after: item.after() }
    }
}

impl WaitIn {
    pub fn is_empty(&self) -> bool {
        self.not_before.is_none() && self.after_item.is_none()
    }

    pub fn from_data(data: Option<&Value>) -> Result<Self, String> {
        let not_before = match data.and_then(|d| d.get("not_before")) {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(s)) => Some(Some(s.clone())),
            Some(_) => return Err("data.not_before must be a date".into()),
        };
        let after_item = match data.and_then(|d| d.get("after_item")) {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).ok_or("data.after_item must be an item id")?)),
        };
        Ok(WaitIn { not_before, after_item })
    }
}

fn number(text: &str, at: std::ops::Range<usize>) -> Option<u32> {
    let part = text.get(at)?;
    part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok()).flatten()
}

fn literal(text: &str, at: usize, any: &[u8]) -> Option<()> {
    any.contains(text.as_bytes().get(at)?).then_some(())
}

fn real_date(text: &str) -> Option<()> {
    literal(text, 4, b"-")?;
    literal(text, 7, b"-")?;
    let month = time::Month::try_from(u8::try_from(number(text, 5..7)?).ok()?).ok()?;
    time::Date::from_calendar_date(number(text, 0..4)? as i32, month, u8::try_from(number(text, 8..10)?).ok()?).ok()?;
    Some(())
}

fn clock(text: &str, at: usize) -> Option<()> {
    literal(text, at + 2, b":")?;
    (number(text, at..at + 2)? < 24 && number(text, at + 3..at + 5)? < 60).then_some(())
}

fn offset(text: &str) -> Option<()> {
    if text == "Z" {
        return Some(());
    }
    literal(text, 0, b"+-")?;
    literal(text, 3, b":")?;
    (text.len() == 6 && number(text, 1..3)? <= 14 && number(text, 4..6)? < 60).then_some(())
}

fn zone_after_minutes(rest: &str) -> Option<()> {
    let mut rest = rest;
    if let Some(seconds) = rest.strip_prefix(':') {
        (number(seconds, 0..2)? < 60).then_some(())?;
        rest = &seconds[2..];
        if let Some(fraction) = rest.strip_prefix('.') {
            let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0).then_some(())?;
            rest = &fraction[digits..];
        }
    }
    offset(rest)
}

fn shape(text: &str) -> Option<When> {
    if !text.is_ascii() {
        return None;
    }
    real_date(text)?;
    if text.len() == 10 {
        return Some(When::Local(format!("{text} 09:00")));
    }
    literal(text, 10, b" T")?;
    clock(text, 11)?;
    if text.len() == 16 {
        return Some(When::Local(format!("{} {}", &text[..10], &text[11..])));
    }
    zone_after_minutes(&text[16..])?;
    Some(When::Zoned(text.to_string()))
}

pub fn parse_not_before(text: &str) -> Result<When, String> {
    shape(text.trim()).ok_or_else(|| DATE_HELP.to_string())
}

fn too_far(at: i64, now: i64) -> bool {
    at > now + MAX_AHEAD_MS
}

pub fn is_over(item: &ItemRow) -> bool {
    matches!(item.state.as_str(), "closed" | "dismissed") || (item.kind == "script" && item.exit_code.is_some())
}

pub fn can_wait(item: &ItemRow) -> bool {
    item.owner == "agent" && matches!(item.kind.as_str(), "later" | "check") && item.state == "open"
}

pub fn has_wait(item: &ItemRow) -> bool {
    item.not_before.is_some() || item.after_ids.is_some()
}

/// `before` holds the rows of the items `item` comes after; one that is gone is missing from it.
pub fn is_due(item: &ItemRow, before: &[ItemRow], now: i64) -> bool {
    can_wait(item) && has_wait(item) && item.not_before.is_none_or(|at| at <= now) && before.iter().all(is_over)
}

pub async fn before_of(state: &AppState, item: &ItemRow) -> ServiceResult<Vec<ItemRow>> {
    Ok(lq::rows(&state.pool, &item.after()).await?)
}

pub async fn due(state: &AppState, item: &ItemRow, now: i64) -> ServiceResult<bool> {
    Ok(can_wait(item) && has_wait(item) && is_due(item, &before_of(state, item).await?, now))
}

pub async fn view(state: &AppState, item: &ItemRow, now: i64) -> ServiceResult<Option<WaitView>> {
    let Some(text) = describe(state, item, now).await? else { return Ok(None) };
    let before = before_of(state, item).await?;
    let after_item = before.iter().find(|r| !is_over(r)).map(|r| r.id).or_else(|| item.after().first().copied());
    Ok(Some(WaitView { not_before: item.not_before, after_item, due: text == "due", text }))
}

pub fn numbers(ids: &[i64]) -> String {
    ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(", ")
}

pub async fn describe(state: &AppState, item: &ItemRow, now: i64) -> ServiceResult<Option<String>> {
    if !can_wait(item) || !has_wait(item) {
        return Ok(None);
    }
    let before = before_of(state, item).await?;
    if is_due(item, &before, now) {
        return Ok(Some("due".into()));
    }
    let open: Vec<i64> = before.iter().filter(|r| !is_over(r)).map(|r| r.id).collect();
    text_of(state, item.not_before, &open).await.map(Some)
}

async fn text_of(state: &AppState, not_before: Option<i64>, open: &[i64]) -> ServiceResult<String> {
    let mut parts = Vec::new();
    if let Some(at) = not_before {
        parts.push(format!("from {}", wq::local_label(&state.pool, at).await?));
    }
    if !open.is_empty() {
        parts.push(format!("after {}", numbers(open)));
    }
    Ok(parts.join(" and "))
}

/// The wait in words as it would read for a to-do about to get it.
pub async fn describe_new(state: &AppState, wait: &Wait, now: i64) -> ServiceResult<Option<String>> {
    if wait.not_before.is_none() && wait.after.is_empty() {
        return Ok(None);
    }
    let open: Vec<i64> = lq::rows(&state.pool, &wait.after).await?.iter().filter(|r| !is_over(r)).map(|r| r.id).collect();
    if open.is_empty() && wait.not_before.is_none_or(|at| at <= now) {
        return Ok(Some("due".into()));
    }
    text_of(state, wait.not_before, &open).await.map(Some)
}

fn marked(short: &str, wait: &str) -> String {
    short.strip_suffix(')').map_or_else(|| short.to_string(), |head| format!("{head}, {wait})"))
}

/// The open to-dos of a topic as the worker's bootstrap lists them, its due ones first.
pub async fn todo_marks(state: &AppState, topic_id: i64, limit: i64, without: &[i64]) -> ServiceResult<Vec<(i64, String)>> {
    let now = now_ms();
    let mut waits = BTreeMap::new();
    for row in iq::list(&state.pool, Some(topic_id), None, false).await? {
        if let Some(wait) = describe(state, &row, now).await? {
            waits.insert(row.id, wait);
        }
    }
    let mut out: Vec<(i64, String, bool)> = tq::open_todo_items(&state.pool, topic_id, i64::MAX)
        .await?
        .into_iter()
        .filter(|i| !without.contains(&i.id))
        .map(|i| match waits.get(&i.id) {
            Some(wait) => (i.id, marked(&i.short, wait), wait == "due"),
            None => (i.id, i.short, false),
        })
        .collect();
    out.sort_by_key(|(_, _, due)| !due);
    out.truncate(usize::try_from(limit).unwrap_or(0));
    Ok(out.into_iter().map(|(id, short, _)| (id, short)).collect())
}

pub(crate) async fn date_ms(state: &AppState, text: &str, now: i64) -> ServiceResult<i64> {
    let (value, local) = match parse_not_before(text).map_err(ServiceError::BadRequest)? {
        When::Local(v) => (v, true),
        When::Zoned(v) => (v, false),
    };
    let at = wq::local_to_utc_ms(&state.pool, &value, local).await?.ok_or_else(|| ServiceError::BadRequest(DATE_HELP.into()))?;
    if too_far(at, now) {
        return Err(ServiceError::BadRequest("not_before is more than 2 years ahead".into()));
    }
    Ok(at)
}

/// `after` exists for this topic and does not already wait for `item_id`.
pub(crate) async fn check_link(state: &AppState, item_id: Option<i64>, topic_id: Option<i64>, after: i64) -> ServiceResult<ItemRow> {
    if Some(after) == item_id {
        return Err(ServiceError::BadRequest(format!("item {after} cannot wait for itself")));
    }
    let missing = || ServiceError::BadRequest(format!("item {after} does not exist"));
    let row = iq::get(&state.pool, after).await?.ok_or_else(missing)?;
    if row.topic_id != topic_id
        && let Some(other) = row.topic_id
        && tq::get_topic(&state.pool, other).await?.is_some_and(|t| t.private)
    {
        return Err(missing());
    }
    let mut seen = BTreeSet::from([after]);
    let mut next = row.after();
    while let Some(id) = next.pop() {
        if Some(id) == item_id {
            return Err(ServiceError::BadRequest(format!("item {after} already waits for this one")));
        }
        if seen.insert(id)
            && let Some(before) = iq::get(&state.pool, id).await?
        {
            next.extend(before.after());
        }
    }
    Ok(row)
}

/// The links of `current` that are over stay: what was done is what the road map shows.
pub(crate) async fn finished_of(state: &AppState, current: &[i64]) -> ServiceResult<Vec<i64>> {
    Ok(lq::rows(&state.pool, current).await?.iter().filter(|r| is_over(r)).map(|r| r.id).collect())
}

/// The single link of the older `after_item` input: it replaces the open links, null drops every link.
async fn relinked(state: &AppState, item_id: Option<i64>, topic_id: Option<i64>, current: Vec<i64>, after: i64) -> ServiceResult<Vec<i64>> {
    let done = finished_of(state, &current).await?;
    if current.contains(&after) && current.iter().all(|id| *id == after || done.contains(id)) {
        return Ok(current);
    }
    if is_over(&check_link(state, item_id, topic_id, after).await?) {
        return Err(ServiceError::BadRequest(format!("item {after} is already closed: drop after_item")));
    }
    Ok(done.into_iter().chain([after]).collect())
}

/// The wait `item` would have after `input`; None for `item` is a to-do about to be made in `topic_id`.
pub async fn check(state: &AppState, item: Option<&ItemRow>, topic_id: Option<i64>, input: &WaitIn) -> ServiceResult<Wait> {
    if let Some(row) = item
        && !can_wait(row)
    {
        return Err(ServiceError::BadRequest(format!("item {}: only an open to-do of yours (owner agent, later or check) can wait", row.id)));
    }
    let current = item.map(Wait::of).unwrap_or_default();
    let not_before = match &input.not_before {
        None => current.not_before,
        Some(None) => None,
        Some(Some(text)) => Some(date_ms(state, text, now_ms()).await?),
    };
    let after = match input.after_item {
        None => current.after,
        Some(None) => Vec::new(),
        Some(Some(after)) => relinked(state, item.map(|r| r.id), topic_id, current.after, after).await?,
    };
    Ok(Wait { not_before, after })
}

pub async fn set(state: &AppState, item: &ItemRow, input: &WaitIn) -> ServiceResult<ItemRow> {
    let wait = check(state, Some(item), item.topic_id, input).await?;
    write(state, item.id, wait).await
}

pub async fn write(state: &AppState, id: i64, wait: Wait) -> ServiceResult<ItemRow> {
    if !wq::set_wait(&state.pool, id, wait.not_before, &wait.after, now_ms()).await? {
        return Err(ServiceError::Conflict("the item changed since you read it".into()));
    }
    iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(state: &str) -> ItemRow {
        ItemRow { id: 1, kind: "later".into(), owner: "agent".into(), state: state.into(), ..Default::default() }
    }

    #[test]
    fn dates_take_a_day_a_local_time_or_an_offset() {
        assert_eq!(parse_not_before("2027-01-05"), Ok(When::Local("2027-01-05 09:00".into())));
        assert_eq!(parse_not_before(" 2027-01-05 14:30 "), Ok(When::Local("2027-01-05 14:30".into())));
        assert_eq!(parse_not_before("2027-01-05T14:30"), Ok(When::Local("2027-01-05 14:30".into())));
        for zoned in ["2027-01-05T14:30:00+01:00", "2027-01-05T14:30Z", "2027-01-05T14:30:00.250-05:30"] {
            assert_eq!(parse_not_before(zoned), Ok(When::Zoned(zoned.into())), "{zoned}");
        }
        for bad in ["2026-02-31", "2027-13-01", "2027-1-5", "tomorrow", "", "2027-01-05 24:00", "2027-01-05 14:60", "2027-01-05T14:30:00", "2027-01-05T14:30+25:00", "2027-01-05x14:30", "2027-01-05T14:30:00.Z"] {
            assert!(parse_not_before(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_date_three_years_ahead_is_too_far() {
        let day = 24 * 3600 * 1000;
        assert!(too_far(3 * 365 * day, 0));
        assert!(!too_far(365 * day, 0));
        assert!(!too_far(-day, 0));
    }

    #[test]
    fn an_item_is_over_once_ended_or_once_its_script_ran() {
        assert!(!is_over(&item("open")));
        assert!(!is_over(&item("selected")));
        assert!(is_over(&item("closed")));
        assert!(is_over(&item("dismissed")));
        let mut script = ItemRow { kind: "script".into(), ..item("open") };
        assert!(!is_over(&script));
        script.exit_code = Some(1);
        assert!(is_over(&script));
    }

    #[test]
    fn due_needs_the_date_passed_and_every_item_before_over() {
        let mut row = item("open");
        assert!(!is_due(&row, &[], 100), "no wait never comes due");
        row.not_before = Some(100);
        assert!(!is_due(&row, &[], 99));
        assert!(is_due(&row, &[], 100));
        row.after_ids = Some("2,3".into());
        assert!(!is_due(&row, &[item("closed"), item("open")], 100));
        assert!(is_due(&row, &[item("closed"), item("dismissed")], 100));
        assert!(!is_due(&row, &[item("closed")], 99));
        row.not_before = None;
        assert!(is_due(&row, &[], 0), "a linked item that is gone is over");
        assert!(!is_due(&ItemRow { owner: "person".into(), ..row.clone() }, &[], 0));
    }

    #[test]
    fn a_wait_goes_inside_the_own_to_do_mark() {
        assert_eq!(marked("back up (your own to-do)", "after #12"), "back up (your own to-do, after #12)");
    }

    #[test]
    fn wait_data_tells_absent_from_cleared() {
        use serde_json::json;
        assert!(WaitIn::from_data(Some(&json!({"id": 1}))).unwrap().is_empty());
        let w = WaitIn::from_data(Some(&json!({"not_before": null, "after_item": "12"}))).unwrap();
        assert_eq!((w.not_before, w.after_item), (Some(None), Some(Some(12))));
        assert!(WaitIn::from_data(Some(&json!({"after_item": "x"}))).is_err());
        assert!(WaitIn::from_data(Some(&json!({"not_before": 5}))).is_err());
    }
}
