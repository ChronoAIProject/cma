use super::{error, routes::output::OutputQuery};
use axum::{
    extract::{rejection::QueryRejection, Query},
    http::{HeaderMap, Uri},
    response::Response,
};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ReplayQuery {
    starting_after: Option<u64>,
}

pub(super) fn retrieve(
    query: Result<Query<BTreeMap<String, String>>, QueryRejection>,
) -> Result<(), Box<Response>> {
    match query {
        Ok(Query(query)) if query.is_empty() => Ok(()),
        _ => Err(Box::new(error::field(
            "query",
            "responses_field_unsupported",
            "Retrieve the durable response without query parameters. Use the documented events extension for replay.",
        ))),
    }
}

pub(super) fn replay_cursor(
    query: Result<Query<ReplayQuery>, QueryRejection>,
    headers: &HeaderMap,
) -> Result<Option<u64>, Box<Response>> {
    let Ok(Query(query)) = query else {
        return Err(Box::new(error::field(
            "query",
            "invalid_replay_cursor",
            "Only starting_after is supported by this replay extension.",
        )));
    };
    if headers.get_all("last-event-id").iter().count() > 1 {
        return Err(Box::new(error::field(
            "Last-Event-ID",
            "invalid_replay_cursor",
            "Supply one Last-Event-ID cursor.",
        )));
    }
    let header = match headers.get("last-event-id") {
        None => None,
        Some(value) => match value
            .to_str()
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
        {
            Some(value) => Some(value),
            None => {
                return Err(Box::new(error::field(
                    "Last-Event-ID",
                    "invalid_replay_cursor",
                    "Last-Event-ID must be an unsigned event sequence number.",
                )))
            }
        },
    };
    if header
        .zip(query.starting_after)
        .is_some_and(|(a, b)| a != b)
    {
        return Err(Box::new(error::field(
            "starting_after",
            "invalid_replay_cursor",
            "The query cursor and Last-Event-ID must agree.",
        )));
    }
    Ok(query.starting_after.or(header))
}

pub(super) fn output(
    query: Result<Query<OutputQuery>, QueryRejection>,
) -> Result<OutputQuery, Box<Response>> {
    query.map(|Query(query)| query).map_err(|_| {
        Box::new(error::field(
            "after",
            "invalid_output_cursor",
            "Use the returned output-page cursor.",
        ))
    })
}

/// Check request syntax before the observation relay looks up the Response.
pub fn validate_response_read_query(uri: &Uri, headers: &HeaderMap) -> Result<(), Box<Response>> {
    let suffix = uri
        .path()
        .strip_prefix("/api/v2/responses/")
        .and_then(|tail| tail.split_once('/'))
        .map(|(_, suffix)| suffix);
    match suffix {
        Some("events") => replay_cursor(Query::try_from_uri(uri), headers).map(|_| ()),
        Some("output") => output(Query::try_from_uri(uri)).map(|_| ()),
        _ => retrieve(Query::try_from_uri(uri)),
    }
}
