//! Decisions over decoded cursor fields and observations of index definitions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Check cursor shape, integer id and exhaustion before reading a batch. Forward its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires id == Some(Some(0i64)) ==> read.requires(()), ensures cursor_entries_rule(id, read, entries_view(result))))]
pub fn read_entries<T: Copy>(
    id: Option<Option<i64>>,
    read: impl FnOnce() -> Option<Vec<Option<T>>>,
) -> Result<Vec<T>, &'static str> {
    match id {
        None => return Err("Query index cursor malformed"),
        Some(None) => return Err("Query index cursor id malformed"),
        Some(Some(0)) => (),
        Some(Some(_)) => return Err("Query index inventory exceeds bound"),
    }
    let batch = read();
    match batch {
        Some(rows) => batch_entries(Some(rows.as_slice())),
        None => batch_entries(None),
    }
}

/// Rule — Return all batch entries in their original order, rejecting a missing batch or any malformed entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_entries_rule(batch_view(batch), entries_view(result))))]
pub fn batch_entries<T: Copy>(batch: Option<&[Option<T>]>) -> Result<Vec<T>, &'static str> {
    let Some(rows) = batch else {
        return Err("Query index batch malformed");
    };
    let mut entries = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            batch == Some(rows), index <= rows.len(),
            entries@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] rows@[i] == Some(entries@[i]),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let Some(entry) = rows[index] else {
            return Err("Query index entry malformed");
        };
        entries.push(entry);
        index += 1;
    }
    Ok(entries)
}

/// Rule — Require both key lists, equal lengths, and an equal field and value at every position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires boolean_observations_ready(equal), ensures ordered_keys_rule(left, right, equal, result)))]
pub fn ordered_keys<T: Copy>(
    left: Option<&[T]>,
    right: Option<&[T]>,
    equal: impl Fn((T, T)) -> bool,
) -> bool {
    let (Some(a), Some(b)) = (left, right) else {
        return false;
    };
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left == Some(a), right == Some(b),
            index <= a.len(), a.len() == b.len(),
            boolean_observations_ready(equal),
            forall |i: int| 0 <= i < index ==>
                #[trigger] observes_yes(equal, (a@[i], b@[i])),
        decreases a.len() - index
    ))]
    while index < a.len() {
        if !equal((a[index], b[index])) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum IndexProbe {
    Name,
    Keys,
    Options,
}

/// Rule — Refuse default collation before matching. Request creation only with no candidate; accept only one exact candidate.
/// A successful result says whether the desired definition needs to be created.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires collation_free(collations@, collations.len() as int) ==> index_observations_ready(collations.len(), observe), ensures strict_index_rule(collations@, observe, result)))]
pub fn strict_index(
    collations: &[(Option<&str>, bool)],
    observe: impl Fn((usize, IndexProbe)) -> bool,
) -> Result<bool, &'static str> {
    let count = collations.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count, count == collations.len(),
            collation_free(collations@, index as int),
        decreases count - index
    ))]
    while index < count {
        let (name, has_collation) = collations[index];
        let is_id = match name {
            Some(name) => name == "_id_",
            None => false,
        };
        if is_id && has_collation {
            return Err("Query collection has an unreviewed default collation");
        }
        index += 1;
    }

    index = 0;
    let mut found = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count, count == collations.len(), index_observations_ready(count, observe),
            collation_free(collations@, count as int),
            unique_candidate(observe, index, found),
            forall |i: usize|
            #![trigger observe.ensures(((i, IndexProbe::Name),), true)]
            #![trigger observe.ensures(((i, IndexProbe::Keys),), true)]
            (observe.ensures(((i, IndexProbe::Name),), true)
                || observe.ensures(((i, IndexProbe::Keys),), true)) ==> candidate(observe, i),
        decreases count - index
    ))]
    while index < count {
        if observe((index, IndexProbe::Name)) || observe((index, IndexProbe::Keys)) {
            if found.is_some() {
                return Err("Query index key or option drift");
            }
            found = Some(index);
        }
        index += 1;
    }

    let Some(index) = found else {
        return Ok(true);
    };
    if !observe((index, IndexProbe::Name))
        || !observe((index, IndexProbe::Keys))
        || !observe((index, IndexProbe::Options))
    {
        return Err("Query index key or option drift");
    }
    Ok(false)
}

/// Rule — Require every desired non-key value, and permit only v and ns as unlisted fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires boolean_observations_ready(equal), boolean_observations_ready(listed), ensures index_options_rule(expected@, observed@, equal, listed, result)))]
pub fn index_options<'a, T: Copy>(
    expected: &[(&'a str, T)],
    observed: &[&'a str],
    equal: impl Fn((&'a str, T)) -> bool,
    listed: impl Fn(&'a str) -> bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.len(), boolean_observations_ready(equal),
            expected_options_match(expected@, index as int, equal),
        decreases expected.len() - index
    ))]
    while index < expected.len() {
        let (name, value) = expected[index];
        let exact = name == "key" || equal((name, value));
        if !exact {
            return false;
        }
        index += 1;
    }

    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= observed.len(), boolean_observations_ready(listed),
            expected_options_match(expected@, expected@.len() as int, equal),
            observed_options_known(observed@, index as int, listed),
        decreases observed.len() - index
    ))]
    while index < observed.len() {
        let name = observed[index];
        let permitted = name == "v" || name == "ns" || listed(name);
        if !permitted {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_reply_rule(reply, result)))]
pub fn inventory_reply<T>(reply: Result<T, Option<i32>>) -> Result<Option<T>, &'static str> {
    match reply {
        Ok(document) => Ok(Some(document)),
        Err(Some(26)) => Ok(None),
        Err(_) => Err("Query index inventory unavailable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_index_rule(verdict, desired, result)))]
pub fn pending_index<T>(
    verdict: Result<bool, &'static str>,
    desired: T,
) -> Result<Option<T>, &'static str> {
    match verdict {
        Ok(true) => Ok(Some(desired)),
        Ok(false) => Ok(None),
        Err(reason) => Err(reason),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ListIndexesPlan<'a> {
    pub command: &'static str,
    pub collection: &'a str,
    pub batch_size: i32,
    pub max_time_ms: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures list_indexes_rule(collection, result)))]
pub fn list_indexes_plan(collection: &str) -> ListIndexesPlan<'_> {
    ListIndexesPlan {
        command: "listIndexes",
        collection,
        batch_size: 64,
        max_time_ms: 5000,
    }
}
