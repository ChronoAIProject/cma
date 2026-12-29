use super::error::Error;
use crate::decimal_cursor::parse_decimal;
use crate::replay_rules::{event_cursor, page_cursor, valid_incarnation, CursorRefusal};
use layer2_core::sandbox::AgentEventStreamHeader;
use sha2::{Digest, Sha256};

pub(super) fn incarnation(header: &AgentEventStreamHeader) -> String {
    let bytes = serde_json::to_vec(&("cma.agent.cursor.v1", &header.id, &header.created_at))
        .expect("typed cursor identity serializes");
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn event(incarnation: &str, sequence: u64) -> String {
    format!("ag1.{incarnation}.{sequence}")
}
pub(super) fn page(incarnation: &str, through: u64, after: u64) -> String {
    format!("ags1.{incarnation}.{through}.{after}")
}
fn parts<'a>(value: &'a str, prefix: &str, count: usize) -> Result<Vec<&'a str>, Error> {
    if value.len() > 128 {
        return Err(Error::Cursor);
    }
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != count
        || parts[0] != prefix
        || !valid_incarnation(parts[1].as_bytes())
    {
        return Err(Error::Cursor);
    }
    Ok(parts)
}
pub(super) fn parse_event(value: &str, identity: &str, head: u64) -> Result<u64, Error> {
    let parts = parts(value, "ag1", 3)?;
    event_cursor(parse_decimal(parts[2]), head, parts[1] == identity).map_err(refusal)
}
pub(super) fn parse_page(value: &str, identity: &str, head: u64) -> Result<(u64, u64), Error> {
    let parts = parts(value, "ags1", 4)?;
    page_cursor(
        parse_decimal(parts[3]),
        parse_decimal(parts[2]),
        head,
        parts[1] == identity,
    )
    .map_err(refusal)
}

fn refusal(error: CursorRefusal) -> Error {
    match error {
        CursorRefusal::Malformed => Error::Cursor,
        CursorRefusal::WrongIncarnation => Error::Incarnation,
        CursorRefusal::BeyondHead => Error::BeyondHead,
    }
}
