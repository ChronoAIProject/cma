verus! {

pub open spec fn erasure_supplement_identity_rule(
    debt: &SupplementalDebt,
    sandbox: &str,
    expected_shard: i64,
    accepted: bool,
) -> bool {
    let authority = debt.captured_generation matches Some(generation)
        && generation == debt.generation && generation >= 1 && debt.fence >= 1;
    let target = (debt.resource_id matches Some(id) && id@ == sandbox@)
        && (debt.resource_kind matches Some(kind) && kind@ == "sandbox"@)
        && (debt.debt_kind matches Some(kind) && kind@ == "credential_revoke"@)
        && debt.shard == expected_shard;
    let envelope = debt.field_count == 3 && debt.null_source && debt.exact_payload;
    accepted <==> authority && target && envelope
}

pub open spec fn erasure_supplement_key_rule(
    id: Option<&str>,
    debt_key: Option<&str>,
    expected: &str,
    accepted: bool,
) -> bool {
    accepted <==> match (id, debt_key) {
        (Some(id), Some(key)) => id@ == expected@ && key@ == expected@,
        _ => false,
    }
}


pub open spec fn listed_supplement(keys: Seq<&str>, prefix: int, text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < prefix && #[trigger] keys[i]@ == text
}

pub open spec fn distinct_supplements(keys: Seq<&str>, prefix: int) -> bool {
    forall |i: int, j: int| 0 <= i < j < prefix ==> #[trigger] keys[i]@ != #[trigger] keys[j]@
}

pub open spec fn erasure_supplement_outstanding_rule(
    keys: Seq<&str>, outstanding: Option<HashSet<String>>,
) -> bool {
    match outstanding {
        None => !distinct_supplements(keys, keys.len() as int),
        Some(pending) => {
            &&& distinct_supplements(keys, keys.len() as int)
            &&& vstd::std_specs::hash::hash_set_inv(&pending)
            &&& forall |text: Seq<char>| #[trigger] pending.deep_view().contains(text)
                == listed_supplement(keys, keys.len() as int, text)
        }
    }
}

pub open spec fn erasure_supplement_receipt_rule(
    before: Set<Seq<char>>, key: Seq<char>, settled: bool, after: Set<Seq<char>>, accepted: bool,
) -> bool {
    &&& accepted == (settled && before.contains(key))
    &&& after =~= (if accepted { before.remove(key) } else { before })
}

pub open spec fn erasure_supplements_complete_rule(
    outstanding: Set<Seq<char>>, complete: bool,
) -> bool {
    complete == (outstanding =~= Set::<Seq<char>>::empty())
}

pub open spec fn erasure_supplemental_write_rule(
    prior: Option<&[bool]>, write: SupplementalWrite,
) -> bool {
    let complete = prior matches Some(fields)
        && fields@.len() == 14
        && (forall |i: int| 0 <= i < 14 ==> #[trigger] fields@[i]);
    match write {
        SupplementalWrite::Insert => prior is None,
        SupplementalWrite::Reuse => complete,
        SupplementalWrite::Refuse => prior is Some && !complete,
    }
}

}
