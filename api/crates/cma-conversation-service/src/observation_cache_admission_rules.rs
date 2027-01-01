//! Ordered read fences and admission for bounded immutable Observation pages.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_cache_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationReadiness {
    Refused,
    InspectSecond,
    Available,
}

// Rule — The second readiness sample is reached only after the first succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_readiness_rule(first, second, result)
))]
pub fn observation_readiness(first: bool, second: Option<bool>) -> ObservationReadiness {
    match (first, second) {
        (true, None) => ObservationReadiness::InspectSecond,
        (true, Some(true)) => ObservationReadiness::Available,
        _ => ObservationReadiness::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePageAdmission {
    Skip,
    InspectLease,
    InspectStore,
    Insert,
}

// Rule — A complete page fits both bounds before consulting the exact lane and Store readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_page_admission_rule(bytes, limit, entries, live, ready, result)
))]
pub fn observation_page_admission(
    bytes: usize,
    limit: usize,
    entries: usize,
    live: Option<bool>,
    ready: Option<bool>,
) -> SourcePageAdmission {
    if bytes > limit || entries > 201 {
        return SourcePageAdmission::Skip;
    }
    match (live, ready) {
        (None, _) => SourcePageAdmission::InspectLease,
        (Some(true), None) => SourcePageAdmission::InspectStore,
        (Some(true), Some(true)) => SourcePageAdmission::Insert,
        _ => SourcePageAdmission::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationOutputAdmission {
    Skip,
    InspectLease,
    InspectStore,
    Encode,
    Insert,
}

// Rule — A serialized window must fit before the lease and Store are sampled.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_window_admission_rule(bytes, limit, live, ready, result)
))]
pub fn observation_window_admission(
    bytes: usize,
    limit: usize,
    live: Option<bool>,
    ready: Option<bool>,
) -> ObservationOutputAdmission {
    if bytes > limit {
        return ObservationOutputAdmission::Skip;
    }
    match (live, ready) {
        (None, _) => ObservationOutputAdmission::InspectLease,
        (Some(true), None) => ObservationOutputAdmission::InspectStore,
        (Some(true), Some(true)) => ObservationOutputAdmission::Insert,
        _ => ObservationOutputAdmission::Skip,
    }
}

// Rule — Encode a memo only after reading the live lease and ready Store, then apply the byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_memo_admission_rule(live, ready, bytes, limit, result)
))]
pub fn observation_memo_admission(
    live: bool,
    ready: Option<bool>,
    bytes: Option<usize>,
    limit: usize,
) -> ObservationOutputAdmission {
    match (live, ready, bytes) {
        (true, None, _) => ObservationOutputAdmission::InspectStore,
        (true, Some(true), None) => ObservationOutputAdmission::Encode,
        (true, Some(true), Some(bytes)) if bytes <= limit => ObservationOutputAdmission::Insert,
        _ => ObservationOutputAdmission::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationPageRead<'a, Page> {
    Lookup(&'a [u8]),
    Cached(Page),
    Load,
}

// Rule — A cache hit must be for the original key, with a load on a miss or absent key.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures observation_page_read_rule(key, &observed, &step)
))]
pub fn observation_page_read<'a, Page>(
    key: Option<&'a [u8]>,
    observed: Option<Option<Page>>,
) -> ObservationPageRead<'a, Page> {
    match (key, observed) {
        (Some(key), None) => ObservationPageRead::Lookup(key),
        (Some(_), Some(Some(page))) => ObservationPageRead::Cached(page),
        _ => ObservationPageRead::Load,
    }
}

// Rule — Add the sizes of all encoded entries in order or return the first original encoding error.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires source_page_weight_answers(rows, encode), source_page_overflow_ready(overflow),
    ensures source_page_weight_rule(rows, encode, &out),
))]
pub fn source_page_weight<'a, Row, Error>(
    rows: &'a [Row],
    encode: impl Fn(&'a Row) -> Result<usize, Error>,
    overflow: impl Fn(usize, usize),
) -> Result<usize, Error> {
    let mut index = 0;
    let mut bytes = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            source_page_weight_answers(rows, encode),
            source_page_overflow_ready(overflow),
            index <= rows.len(),
            bytes == encoded_prefix_weight(rows, encode, index),
            forall |i: int| 0 <= i < index ==> #[trigger] encoded_reply(&rows@[i], encode) is Ok,
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        let answer = encode(row);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(encode.ensures((row,), answer));
            assert(encode.ensures((row,), encoded_reply(row, encode)));
            assert(answer == encoded_reply(row, encode));
        }
        let size = match answer {
            Ok(size) => size,
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(encoded_reply(row, encode) == Err(error));
                    assert(source_page_first_encoding_error(rows, encode, index as int, &error));
                }
                return Err(error);
            }
        };
        let room = usize::MAX - bytes;
        let next = if size > room {
            overflow(bytes, size);
            size - room - 1
        } else {
            bytes + size
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(encoded_reply(&rows@[index as int], encode) == Ok(size));
            assert(encoded_prefix_weight(rows, encode, (index + 1) as usize)
                == page_weight_step(encoded_prefix_weight(rows, encode, index), size));
            assert(next == page_weight_step(bytes, size));
        }
        bytes = next;
        index += 1;
    }
    Ok(bytes)
}

// Rule — Separate fold memos by their original type bytes and complete fingerprint using the fold tag.
#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures observation_fold_memo_key_rule(name, fingerprint, &key),
))]
pub fn observation_fold_memo_key(name: &[u8], fingerprint: &[u8; 32]) -> Vec<u8> {
    let mut key = vec![3];
    key.extend_from_slice(name);
    key.extend_from_slice(fingerprint);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(key@ == seq![3u8] + name@ + fingerprint@);
    }
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationFoldMemo<Value> {
    Keep,
    Record(Value, usize),
}

// Rule — Insert only a replacement returned by the original fold updater, using its exact value and weight.
#[cfg_attr(verus_keep_ghost, verus_spec(update =>
    ensures observation_fold_memo_update_rule(&observed, &update),
))]
pub fn observation_fold_memo_update<Value>(
    observed: Option<(Value, usize)>,
) -> ObservationFoldMemo<Value> {
    match observed {
        Some((value, weight)) => ObservationFoldMemo::Record(value, weight),
        None => ObservationFoldMemo::Keep,
    }
}
