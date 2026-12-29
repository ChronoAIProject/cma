use super::error::Error;
use crate::replay_rules::{
    cursor_shape_matches, parse_event_coordinates, parse_page_coordinates, CursorRefusal,
};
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
fn parts<'a, const N: usize>(value: &'a str, prefix: &str) -> Result<[&'a str; N], Error> {
    if value.len() > 128 {
        return Err(Error::Cursor);
    }
    let mut split = value.split('.');
    let mut fields = [""; N];
    for field in &mut fields {
        *field = split.next().ok_or(Error::Cursor)?;
    }
    if split.next().is_some()
        || !cursor_shape_matches(value.len(), fields[0] == prefix, fields[1].as_bytes())
    {
        return Err(Error::Cursor);
    }
    Ok(fields)
}
pub(super) fn parse_event(value: &str, identity: &str, head: u64) -> Result<u64, Error> {
    parse_event_coordinates(parts(value, "ag1")?, identity, head).map_err(refusal)
}
pub(super) fn parse_page(value: &str, identity: &str, head: u64) -> Result<(u64, u64), Error> {
    parse_page_coordinates(parts(value, "ags1")?, identity, head).map_err(refusal)
}

fn refusal(error: CursorRefusal) -> Error {
    match error {
        CursorRefusal::Malformed => Error::Cursor,
        CursorRefusal::WrongIncarnation => Error::Incarnation,
        CursorRefusal::BeyondHead => Error::BeyondHead,
    }
}
