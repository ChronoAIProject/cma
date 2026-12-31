use super::error::Error;
use crate::replay_rules::{
    agent_follow_default, agent_snapshot_default, decoded_query_field_valid, event_query_fits,
    tail_query, TailHeader, TailRefusal,
};
use axum::http::HeaderMap;
use std::collections::BTreeMap;

// formal: core — Bound the raw query before decoding and check each decoded name against the route and its predecessors. | replay_rules::decoded_query_field_valid
fn query(raw: Option<String>, allowed: &[&str]) -> Result<BTreeMap<String, String>, Error> {
    let raw = raw.unwrap_or_default();
    if !event_query_fits(raw.len()) {
        return Err(Error::Query);
    }
    let entries: Vec<(String, String)> =
        serde_urlencoded::from_str(&raw).map_err(|_| Error::Query)?;
    let mut seen = Vec::with_capacity(entries.len());
    for (key, _) in &entries {
        if !decoded_query_field_valid(allowed, &seen, key) {
            return Err(Error::Query);
        }
        seen.push(key.as_str());
    }
    Ok(entries.into_iter().collect())
}
// formal: no decision — Supply the empty head field list and discard the successful map.
pub(super) fn head(raw: Option<String>) -> Result<(), Error> {
    query(raw, &[]).map(|_| ())
}
// formal: core — Resolve the optional limit and carry the original page cursor. | replay_rules::agent_snapshot_default
pub(super) fn snapshot(raw: Option<String>) -> Result<(u16, Option<String>), Error> {
    let mut query = query(raw, &["limit", "page_cursor"])?;
    let limit =
        agent_snapshot_default(query.get("limit").map(String::as_str)).ok_or(Error::Query)?;
    Ok((limit, query.remove("page_cursor")))
}
// formal: core — Resolve follow and apply the ordered header and query cursor checks. | replay_rules::tail_query
pub(super) fn tail(
    raw: Option<String>,
    headers: &HeaderMap,
) -> Result<(Option<String>, bool), Error> {
    let query = query(raw, &["after_cursor", "follow"])?;
    let follow = agent_follow_default(query.get("follow").map(String::as_str));
    let mut values = headers.get_all("last-event-id").iter();
    let header = match (values.next(), values.next()) {
        (_, Some(_)) => TailHeader::Repeated,
        (Some(value), None) => match value.to_str() {
            Ok(value) => TailHeader::Cursor(value),
            Err(_) => TailHeader::Invalid,
        },
        (None, None) => TailHeader::Missing,
    };
    tail_query(
        follow,
        query.get("after_cursor").map(String::as_str),
        header,
    )
    .map(|(cursor, follow)| (cursor.map(str::to_owned), follow))
    .map_err(|refusal| match refusal {
        TailRefusal::Query => Error::Query,
        TailRefusal::Cursor => Error::Cursor,
    })
}
