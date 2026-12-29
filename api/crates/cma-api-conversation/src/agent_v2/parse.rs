use super::error::Error;
use crate::decimal_cursor::parse_decimal;
use crate::replay_rules::{event_query_fits, snapshot_limit, tail_query, TailHeader, TailRefusal};
use axum::http::HeaderMap;
use std::collections::BTreeMap;

fn query(raw: Option<String>, allowed: &[&str]) -> Result<BTreeMap<String, String>, Error> {
    let raw = raw.unwrap_or_default();
    if !event_query_fits(raw.len()) {
        return Err(Error::Query);
    }
    let entries: Vec<(String, String)> =
        serde_urlencoded::from_str(&raw).map_err(|_| Error::Query)?;
    let mut result = BTreeMap::new();
    for (key, value) in entries {
        if !allowed.contains(&key.as_str()) || result.insert(key, value).is_some() {
            return Err(Error::Query);
        }
    }
    Ok(result)
}
pub(super) fn head(raw: Option<String>) -> Result<(), Error> {
    query(raw, &[]).map(|_| ())
}
pub(super) fn snapshot(raw: Option<String>) -> Result<(u16, Option<String>), Error> {
    let mut query = query(raw, &["limit", "page_cursor"])?;
    let limit = match query.remove("limit") {
        None => 100,
        Some(value) => snapshot_limit(parse_decimal(&value)).ok_or(Error::Query)?,
    };
    Ok((limit, query.remove("page_cursor")))
}
pub(super) fn tail(
    raw: Option<String>,
    headers: &HeaderMap,
) -> Result<(Option<String>, bool), Error> {
    let mut query = query(raw, &["after_cursor", "follow"])?;
    let follow = match query.remove("follow").as_deref() {
        None | Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    };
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
