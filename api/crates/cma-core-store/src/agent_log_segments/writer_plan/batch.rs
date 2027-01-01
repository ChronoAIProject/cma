//! Metadata copied from the head and the completed BSON batch.

use super::{encoding, preflight::PublicationBinding, rollover::MAX_APPEND_BATCH};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("batch_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchStamp<'a> {
    pub binding: PublicationBinding<'a>,
    pub row_count: i64,
    pub encoded_bytes: i64,
}

// Rule — Bind the retained stamp to the captured head and the observed row count and byte total.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_batch_stamp_rule(head, rows, encoded_bytes, result)))]
pub fn stamp(
    head: PublicationBinding<'_>,
    rows: usize,
    encoded_bytes: i64,
) -> Option<BatchStamp<'_>> {
    if rows > MAX_APPEND_BATCH {
        return None;
    }
    Some(BatchStamp {
        binding: head,
        row_count: rows as i64,
        encoded_bytes,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceRow<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub created: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum AssemblyError<Error> {
    RowIdentity,
    Capacity,
    Encode(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Assembly<Row> {
    pub rows: Vec<Row>,
    pub encoded_bytes: i64,
}

// Rule — Verify the addressed row before encoding and append only the checked BSON buffer.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires encode.requires(()),
        forall|bytes: Vec<u8>| #[trigger] construct.requires((bytes,)),
        batch_codec_answers_once(head, source, old(batch).rows@.len(), old(batch).encoded_bytes, encode, construct),
    ensures writer_batch_step_rule(head, source, old(batch).rows@, old(batch).encoded_bytes,
        encode, construct, final(batch).rows@, final(batch).encoded_bytes, result),
))]
pub fn append<Row, Error>(
    batch: &mut Assembly<Row>,
    head: PublicationBinding<'_>,
    source: SourceRow<'_>,
    encode: impl FnOnce() -> Result<Vec<u8>, Error>,
    construct: impl FnOnce(Vec<u8>) -> Result<Row, Error>,
) -> Result<(), AssemblyError<Error>> {
    if !encoding::row_matches(
        head.agent,
        source.agent,
        head.last_seq,
        batch.rows.len(),
        source.sequence,
        source.created,
    ) {
        return Err(AssemblyError::RowIdentity);
    }
    let bytes = match encode() {
        Ok(bytes) => bytes,
        Err(error) => return Err(AssemblyError::Encode(error)),
    };
    let Some(total) = encoding::encoded_total(batch.encoded_bytes, bytes.len()) else {
        return Err(AssemblyError::Capacity);
    };
    let row = match construct(bytes) {
        Ok(row) => row,
        Err(error) => return Err(AssemblyError::Encode(error)),
    };
    batch.rows.push(row);
    batch.encoded_bytes = total;
    Ok(())
}
