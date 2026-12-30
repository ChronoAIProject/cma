//! Wire commands and acknowledgements for one online index build.
use mongodb::bson::{doc, Document};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("index_build_spec.rs");

/// Use the same signed millisecond value for the command and write concern timeouts.
// formal: core — Construct the driver BSON document with the admitted timeout and original index definition. | BSON boundary | Pass both limits as signed 32-bit fields and preserve the collection, comment and index. | index_build::timeout_millis
pub fn command(
    collection: &str,
    index: Document,
    timeout_seconds: u64,
    comment: &str,
) -> Result<Document, &'static str> {
    let timeout_ms = timeout_millis(timeout_seconds)?;
    Ok(doc! {
        "createIndexes": collection,
        "indexes": [index],
        "maxTimeMS": timeout_ms,
        "writeConcern": {"w": "majority", "wtimeout": timeout_ms},
        "comment": comment,
    })
}

/// Decode the reply and return whether the command created the single index.
// formal: core — Obtain the write concern field presence and signed counts from the BSON driver. | BSON boundary | Pass the original field presence and decode only BSON Int64 and Int32 counts. | index_build::classify_reply
pub fn created(reply: &Document) -> Result<bool, &'static str> {
    classify_reply(
        reply.contains_key("writeConcernError"),
        count(reply, "numIndexesBefore"),
        count(reply, "numIndexesAfter"),
    )
}

// formal: blocked — The BSON driver's typed accessors distinguish Int64 and Int32 from every other BSON type. | index_build::index_build_reply_requires_acknowledgment_and_exact_counts
fn count(reply: &Document, field: &str) -> Option<i64> {
    reply
        .get_i64(field)
        .or_else(|_| reply.get_i32(field).map(i64::from))
        .ok()
}

/// Rule — Convert whole seconds to an exact signed 32-bit millisecond timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_build_timeout_rule(seconds, result)))]
pub fn timeout_millis(seconds: u64) -> Result<i32, &'static str> {
    if seconds > i32::MAX as u64 / 1_000 {
        Err("Query index timeout is too large")
    } else {
        Ok((seconds * 1_000) as i32)
    }
}

/// Rule — A write concern field takes precedence, then require two usable counts and zero or one addition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_build_reply_rule(concern_error, before, after, result)))]
pub fn classify_reply(
    concern_error: bool,
    before: Option<i64>,
    after: Option<i64>,
) -> Result<bool, &'static str> {
    if concern_error {
        return Err("Query index acknowledgement uncertain; inspect and resume");
    }
    let (Some(before), Some(after)) = (before, after) else {
        return Err("index metadata number malformed");
    };
    if before < 0 || before == i64::MAX || after < before || after - before > 1 {
        return Err("Query index result count inconsistent");
    }
    Ok(after > before)
}
