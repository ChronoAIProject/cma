//! Bounded BSON reads by exact string identity.

use std::time::Duration;

use mongodb::{
    bson::{doc, serialize_to_vec, Document},
    options::Hint,
    ClientSession, Collection,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("point_read_spec.rs");

#[derive(Debug)]
pub struct IdRead {
    pub document: Option<Document>,
    pub bytes: Vec<u8>,
    pub total_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdReadError {
    Unavailable,
    Encoding,
    ByteLimit,
}

/// Read through the supplied session. Absent rows contribute zero BSON bytes.
// formal: blocked — The Mongo driver read and BSON encoding run before admission. | point_read::id_read_preserves_session_bytes_and_bound
pub async fn read_by_id(
    collection: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    used: usize,
    limit: usize,
) -> Result<IdRead, IdReadError> {
    let document = collection
        .find_one(doc! {"_id": id})
        .hint(Hint::Name("_id_".into()))
        .max_time(Duration::from_secs(5))
        .session(session)
        .await
        .map_err(|_| IdReadError::Unavailable)?;
    let bytes = match &document {
        Some(value) => serialize_to_vec(value).map_err(|_| IdReadError::Encoding)?,
        None => Vec::new(),
    };
    let total_bytes = next_byte_total(used, bytes.len(), limit).ok_or(IdReadError::ByteLimit)?;
    Ok(IdRead {
        document,
        bytes,
        total_bytes,
    })
}

/// Rule — Admit exactly the mathematical sum when it fits within the inclusive limit.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures byte_total_rule(used, added, limit, total)))]
pub fn next_byte_total(used: usize, added: usize, limit: usize) -> Option<usize> {
    if used <= limit && added <= limit - used {
        Some(used + added)
    } else {
        None
    }
}
