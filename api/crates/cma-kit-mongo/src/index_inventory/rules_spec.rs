verus! {

#[verifier::prophetic]
pub open spec fn cursor_entries_rule<T, B: FnOnce() -> Option<Vec<Option<T>>>>(
    id: Option<Option<i64>>,
    read: B,
    result: Result<Seq<T>, &'static str>,
) -> bool {
    match id {
        None => result == Err("Query index cursor malformed"),
        Some(None) => result == Err("Query index cursor id malformed"),
        Some(Some(value)) => {
            if value != 0 {
                result == Err("Query index inventory exceeds bound")
            } else {
                exists |batch: Option<Vec<Option<T>>>| {
                    &&& #[trigger] read.ensures((), batch)
                    &&& match batch {
                        Some(rows) => batch_entries_rule(Some(rows@), result),
                        None => batch_entries_rule(None, result),
                    }
                }
            }
        },
    }
}

pub open spec fn batch_view<T>(batch: Option<&[Option<T>]>) -> Option<Seq<Option<T>>> {
    match batch {
        Some(rows) => Some(rows@),
        None => None,
    }
}

pub open spec fn entries_view<T>(result: Result<Vec<T>, &'static str>) -> Result<Seq<T>, &'static str> {
    match result {
        Ok(entries) => Ok(entries@),
        Err(error) => Err(error),
    }
}

pub open spec fn batch_entries_rule<T>(
    batch: Option<Seq<Option<T>>>,
    result: Result<Seq<T>, &'static str>,
) -> bool {
    match batch {
        None => result == Err("Query index batch malformed"),
        Some(batch) => match result {
            Ok(entries) => {
                &&& entries.len() == batch.len()
                &&& forall |i: int| 0 <= i < batch.len()
                    ==> #[trigger] batch[i] == Some(entries[i])
            },
            Err(error) => error == "Query index entry malformed"
                && exists |i: int| 0 <= i < batch.len() && #[trigger] batch[i] == None,
        },
    }
}

// A projection used by the core has one Boolean answer for each argument.
// BSON translation and the calling convention supplying these facts are
// exercised through the public wrapper.
#[verifier::prophetic]
pub open spec fn boolean_observations_ready<A, F: Fn(A) -> bool>(observe: F) -> bool {
    &&& forall |arg: A| #[trigger] observe.requires((arg,))
    &&& forall |arg: A| #[trigger] observe.ensures((arg,), false)
        ==> !observe.ensures((arg,), true)
}

#[verifier::prophetic]
pub open spec fn observes_yes<A, F: Fn(A) -> bool>(observe: F, arg: A) -> bool {
    observe.ensures((arg,), true)
}

#[verifier::prophetic]
pub open spec fn ordered_keys_rule<T, F: Fn((T, T)) -> bool>(
    left: Option<&[T]>,
    right: Option<&[T]>,
    equal: F,
    result: bool,
) -> bool {
    let same = match (left, right) {
        (Some(left), Some(right)) => left@.len() == right@.len()
            && forall |i: int| 0 <= i < left@.len()
                ==> observes_yes(equal, (#[trigger] left@[i], right@[i])),
        _ => false,
    };
    result == same
}

#[verifier::prophetic]
pub open spec fn index_observations_ready<F: Fn((usize, IndexProbe)) -> bool>(
    count: usize,
    observe: F,
) -> bool {
    &&& forall |i: usize, probe: IndexProbe| i < count
        ==> #[trigger] observe.requires(((i, probe),))
    &&& forall |i: usize, probe: IndexProbe| i < count
        && #[trigger] observe.ensures(((i, probe),), false)
        ==> !observes_yes(observe, (i, probe))
}

pub open spec fn collation_free(
    collations: Seq<(Option<&str>, bool)>,
    count: int,
) -> bool {
    forall |i: int| 0 <= i < count ==> {
        let row = #[trigger] collations[i];
        !(row.1 && match row.0 {
            Some(name) => name@ == "_id_"@,
            None => false,
        })
    }
}

#[verifier::prophetic]
pub open spec fn candidate<F: Fn((usize, IndexProbe)) -> bool>(observe: F, index: usize) -> bool {
    observes_yes(observe, (index, IndexProbe::Name))
        || observes_yes(observe, (index, IndexProbe::Keys))
}

#[verifier::prophetic]
pub open spec fn unique_candidate<F: Fn((usize, IndexProbe)) -> bool>(
    observe: F,
    count: usize,
    found: Option<usize>,
) -> bool {
    match found {
        None => forall |i: usize| i < count ==> !(#[trigger] candidate(observe, i)),
        Some(selected) => {
            &&& selected < count
            &&& candidate(observe, selected)
            &&& forall |i: usize| i < count && i != selected ==> !(#[trigger] candidate(observe, i))
        },
    }
}

#[verifier::prophetic]
pub open spec fn exact_candidate<F: Fn((usize, IndexProbe)) -> bool>(
    observe: F,
    index: usize,
) -> bool {
    &&& observes_yes(observe, (index, IndexProbe::Name))
    &&& observes_yes(observe, (index, IndexProbe::Keys))
    &&& observes_yes(observe, (index, IndexProbe::Options))
}

#[verifier::prophetic]
pub open spec fn strict_index_rule<F: Fn((usize, IndexProbe)) -> bool>(
    collations: Seq<(Option<&str>, bool)>,
    observe: F,
    result: Result<bool, &'static str>,
) -> bool {
    let count = collations.len() as usize;
    if !collation_free(collations, collations.len() as int) {
        result == Err("Query collection has an unreviewed default collation")
    } else if unique_candidate(observe, count, None) {
        result == Ok(true)
    } else {
        let unique = forall |i: usize, j: usize| i < count && j < count
            && #[trigger] candidate(observe, i) && #[trigger] candidate(observe, j) ==> i == j;
        let exact = forall |i: usize| i < count && #[trigger] candidate(observe, i)
            ==> exact_candidate(observe, i);
        result == if unique && exact { Ok(false) } else { Err("Query index key or option drift") }
    }
}

#[verifier::prophetic]
pub open spec fn expected_options_match<'a, T, F: Fn((&'a str, T)) -> bool>(
    expected: Seq<(&'a str, T)>,
    count: int,
    equal: F,
) -> bool {
    forall |i: int| 0 <= i < count ==> {
        let field = #[trigger] expected[i];
        field.0@ == "key"@ || observes_yes(equal, field)
    }
}

#[verifier::prophetic]
pub open spec fn observed_options_known<'a, F: Fn(&'a str) -> bool>(
    observed: Seq<&'a str>,
    count: int,
    listed: F,
) -> bool {
    forall |i: int| 0 <= i < count ==> {
        let name = #[trigger] observed[i];
        name@ == "v"@ || name@ == "ns"@ || observes_yes(listed, name)
    }
}

#[verifier::prophetic]
pub open spec fn index_options_rule<'a, T, E: Fn((&'a str, T)) -> bool, L: Fn(&'a str) -> bool>(
    expected: Seq<(&'a str, T)>,
    observed: Seq<&'a str>,
    equal: E,
    listed: L,
    result: bool,
) -> bool {
    result == (expected_options_match(expected, expected.len() as int, equal)
        && observed_options_known(observed, observed.len() as int, listed))
}


    pub open spec fn inventory_reply_rule<T>(
        reply: Result<T, Option<i32>>, result: Result<Option<T>, &'static str>,
    ) -> bool {
        &&& (result == Ok(None) <==> reply == Err(Some(26i32)))
        &&& (result == Err("Query index inventory unavailable")
            <==> matches!(reply, Err(code) if code != Some(26i32)))
        &&& match reply {
            Ok(value) => result == Ok(Some(value)),
            Err(_) => true,
        }
    }

    pub open spec fn pending_index_rule<T>(
        verdict: Result<bool, &'static str>,
        desired: T,
        requested: Result<Option<T>, &'static str>,
    ) -> bool {
        &&& (requested == Ok(Some(desired)) <==> verdict == Ok(true))
        &&& (requested == Ok(None) <==> verdict == Ok(false))
        &&& match verdict {
            Err(reason) => requested == Err(reason),
            Ok(_) => true,
        }
    }

    pub open spec fn list_indexes_rule(collection: &str, plan: ListIndexesPlan<'_>) -> bool {
        &&& plan.command@ == "listIndexes"@
        &&& plan.collection@ == collection@
        &&& plan.batch_size == 64
        &&& plan.max_time_ms == 5000
    }
}
