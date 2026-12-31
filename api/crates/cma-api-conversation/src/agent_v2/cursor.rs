use super::error::Error;
use crate::replay_rules::{parse_event_coordinates, parse_page_coordinates, CursorRefusal};
use layer2_core::sandbox::AgentEventStreamHeader;
use sha2::{Digest, Sha256};

// formal: no decision — Encode and hash the original Agent ID and creation time.
pub(super) fn incarnation(header: &AgentEventStreamHeader) -> String {
    let bytes = serde_json::to_vec(&("cma.agent.cursor.v1", &header.id, &header.created_at))
        .expect("typed cursor identity serializes");
    format!("{:x}", Sha256::digest(bytes))
}
// formal: no decision — Format the supplied incarnation and durable event number.
pub(super) fn event(incarnation: &str, sequence: u64) -> String {
    format!("ag1.{incarnation}.{sequence}")
}
// formal: no decision — Format the supplied incarnation and page coordinates.
pub(super) fn page(incarnation: &str, through: u64, after: u64) -> String {
    format!("ags1.{incarnation}.{through}.{after}")
}
// formal: core — Project the string bytes and map the typed wire refusal. | event_coordinates_rule
pub(super) fn parse_event(value: &str, identity: &str, head: u64) -> Result<u64, Error> {
    parse_event_coordinates(value.as_bytes(), identity.as_bytes(), head).map_err(refusal)
}
// formal: core — Project the string bytes and map the typed wire refusal. | page_coordinates_rule
pub(super) fn parse_page(value: &str, identity: &str, head: u64) -> Result<(u64, u64), Error> {
    parse_page_coordinates(value.as_bytes(), identity.as_bytes(), head).map_err(refusal)
}

// formal: core — Keep malformed, foreign and future cursor refusals distinct. | replay_rules::cursor_refusal
fn refusal(error: CursorRefusal) -> Error {
    crate::replay_rules::cursor_refusal(error).into()
}
