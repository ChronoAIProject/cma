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
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            use super::bucket_eligible;

            let all = keys@;
            let end = iter.index();
            assert(
                bucket_retained(all.take(end + 1), cursor)
                    == if bucket_eligible(all[end], cursor)
                        && (bucket_retained(all.take(end), cursor).len() == 0
                            || bucket_retained(all.take(end), cursor).last()@ != all[end]@)
                    {
                        bucket_retained(all.take(end), cursor).push(all[end])
                    } else {
                        bucket_retained(all.take(end), cursor)
                    }
            ) by {
                assert(all.take(end + 1).drop_last() =~= all.take(end));
                assert(all.take(end + 1).last() == all[end]);
            }
        }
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
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(keys@.take(keys@.len() as int) =~= keys@);
        assert(output@ == bucket_retained(keys@, cursor));
    }
    output
}
