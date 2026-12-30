use super::after_cursor;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bucket_spec.rs");

/// Rule — In an already sorted bucket listing, keep the distinct keys strictly following the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_retention_result(keys@, cursor, result@)))]
pub fn bucket_retention(keys: Vec<String>, cursor: Option<&str>) -> Vec<String> {
    let mut output: Vec<String> = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == keys@, output@ == bucket_retained(keys@.take(iter.index()), cursor),
        ensures iter.seq() == keys@, output@ == bucket_retained(keys@.take(iter.index()), cursor),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for key in keys {
        let candidate = key.as_str();
        let include = match cursor {
            Some(cursor) => after_cursor(candidate.as_bytes(), cursor.as_bytes()),
            None => true,
        };
        let duplicate = match output.last() {
            Some(last) => last.as_str() == candidate,
            None => false,
        };
        if include && !duplicate {
            output.push(key);
        }
    }
    output
}
