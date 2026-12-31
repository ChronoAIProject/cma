use super::{error, routes::output::OutputQuery};
use crate::replay_rules::{
    response_query, responses_replay_cursor, retrieve_query, ReplayHeader, ReplayRefusal,
    ResponseQuery,
};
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

// formal: core — Accept only successful decoding with no fields. | replay_rules::retrieve_query
pub(super) fn retrieve(
    query: Result<Query<BTreeMap<String, String>>, QueryRejection>,
) -> Result<(), Box<Response>> {
    if retrieve_query(query.ok().map(|Query(fields)| fields.len())) {
        return Ok(());
    }
    Err(Box::new(error::field(
        "query",
        "responses_field_unsupported",
        "Retrieve the durable response without query parameters. Use the documented events extension for replay.",
    )))
}

// formal: core — Resolve the decoded query and original header occurrence before reporting a typed refusal. | replay_rules::responses_replay_cursor
pub(super) fn replay_cursor(
    query: Result<Query<ReplayQuery>, QueryRejection>,
    headers: &HeaderMap,
) -> Result<Option<u64>, Box<Response>> {
    let query = query
        .map(|Query(query)| query.starting_after)
        .map_err(|_| ());
    let mut values = headers.get_all("last-event-id").iter();
    let header = match values.next() {
        None => ReplayHeader::Missing,
        Some(_) if values.next().is_some() => ReplayHeader::Multiple,
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map_or(ReplayHeader::Invalid, ReplayHeader::Sequence),
    };
    responses_replay_cursor(query, header).map_err(|refusal| {
        let (field, message) = match refusal {
            ReplayRefusal::Query => (
                "query",
                "Only starting_after is supported by this replay extension.",
            ),
            ReplayRefusal::MultipleHeaders => ("Last-Event-ID", "Supply one Last-Event-ID cursor."),
            ReplayRefusal::InvalidHeader => (
                "Last-Event-ID",
                "Last-Event-ID must be an unsigned event sequence number.",
            ),
            ReplayRefusal::Disagreement => (
                "starting_after",
                "The query cursor and Last-Event-ID must agree.",
            ),
        };
        Box::new(error::field(field, "invalid_replay_cursor", message))
    })
}

// formal: no decision — Forward the decoded output query or its fixed decoding failure.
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
// formal: core — Dispatch the exact endpoint suffix to the matching query decoder. | replay_rules::response_query
pub fn validate_response_read_query(uri: &Uri, headers: &HeaderMap) -> Result<(), Box<Response>> {
    let suffix = uri
        .path()
        .strip_prefix("/api/v2/responses/")
        .and_then(|tail| tail.split_once('/'))
        .map(|(_, suffix)| suffix);
    match response_query(suffix) {
        ResponseQuery::Events => replay_cursor(Query::try_from_uri(uri), headers).map(|_| ()),
        ResponseQuery::Output => output(Query::try_from_uri(uri)).map(|_| ()),
        ResponseQuery::Retrieve => retrieve(Query::try_from_uri(uri)),
    }
}
