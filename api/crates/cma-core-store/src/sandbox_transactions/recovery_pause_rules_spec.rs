verus! {

pub open spec fn literal_integer_rule(literal: LiteralKind, needed: bool) -> bool {
    needed <==> literal is Int64
}

/// What one row stores about its lease and the recorded Pause.
pub ghost struct SuccessorRow<I> {
    pub kind: spec_fn(Seq<char>) -> Seq<char>,
    pub fence: int,
    pub admitted: Option<int>,
    pub status: Seq<char>,
    pub pause: I,
}

pub open spec fn named_kind(kinds: Seq<&'static str>, kind: Seq<char>) -> bool {
    exists|i: int| 0 <= i < kinds.len() && #[trigger] kinds[i]@ == kind
}

pub open spec fn first_fence<I>(row: SuccessorRow<I>) -> int {
    match row.admitted { Some(fence) => fence, None => row.fence }
}

/// The meaning of one condition on a row.
pub open spec fn term_holds<I>(term: SuccessorTerm<I>, row: SuccessorRow<I>) -> bool {
    match term {
        SuccessorTerm::Object(field) => (row.kind)(field@) == "object"@,
        SuccessorTerm::Stored(field, kinds) => named_kind(kinds@, (row.kind)(field@)),
        SuccessorTerm::FenceFrom(fence) => row.fence >= fence,
        SuccessorTerm::FirstFence(fence) => first_fence(row) == fence,
        SuccessorTerm::Status(states) => named_kind(states@, row.status),
        SuccessorTerm::Pause(pause) => row.pause == pause,
    }
}

pub open spec fn all_hold<I>(terms: Seq<SuccessorTerm<I>>, row: SuccessorRow<I>) -> bool {
    forall|i: int| 0 <= i < terms.len() ==> term_holds(#[trigger] terms[i], row)
}

pub open spec fn integer_kind(kind: Seq<char>) -> bool {
    kind == "int"@ || kind == "long"@
}

pub open spec fn absent_kind(kind: Seq<char>) -> bool {
    kind == "missing"@ || kind == "null"@
}

/// The Pause that continues the update.
pub open spec fn pause_continues<I>(next: i64, expected: Option<I>, row: SuccessorRow<I>) -> bool {
    &&& (row.kind)("op_lease"@) == "object"@
    &&& integer_kind((row.kind)("op_lease.op_fence"@))
    &&& row.fence >= next
    &&& integer_kind((row.kind)("op_lease.admitted_fence"@)) || absent_kind((row.kind)("op_lease.admitted_fence"@))
    &&& first_fence(row) == next
    &&& row.status == "pausing"@ || row.status == "paused"@ || row.status == "active"@
    &&& (row.kind)("op_image_update_result.recovery_pause"@) == "object"@
    &&& ((row.kind)("op_image_update_result.recovery_pause.notice"@) == "string"@
        || (row.kind)("op_image_update_result.recovery_pause.notice"@) == "null"@)
    &&& expected matches Some(pause) ==> row.pause == pause
}

pub open spec fn successor_terms_rule<I>(next: i64, expected: Option<I>, terms: Seq<SuccessorTerm<I>>) -> bool {
    forall|row: SuccessorRow<I>| #[trigger] all_hold(terms, row) <==> pause_continues(next, expected, row)
}

pub open spec fn stored_fence_kinds_rule(optional: bool, kinds: Seq<&'static str>) -> bool {
    forall|kind: Seq<char>| #[trigger] named_kind(kinds, kind) <==> integer_kind(kind) || optional && absent_kind(kind)
}

/// The kinds that the production body lists.
spec fn fence_kinds_listed(optional: bool, kinds: Seq<&'static str>) -> bool {
    if optional {
        kinds.len() == 4 && kinds[0]@ == "missing"@ && kinds[1]@ == "null"@ && kinds[2]@ == "int"@ && kinds[3]@ == "long"@
    } else {
        kinds.len() == 2 && kinds[0]@ == "int"@ && kinds[1]@ == "long"@
    }
}

/// The conditions that the production body lists.
spec fn successor_terms_listed<I>(next: i64, expected: Option<I>, terms: Seq<SuccessorTerm<I>>) -> bool {
    &&& terms.len() == 8 + (if expected is Some { 1int } else { 0int })
    &&& (terms[0] matches SuccessorTerm::Object(field) && field@ == "op_lease"@)
    &&& (terms[1] matches SuccessorTerm::Stored(field, kinds) && field@ == "op_lease.op_fence"@ && stored_fence_kinds_rule(false, kinds@))
    &&& terms[2] == SuccessorTerm::<I>::FenceFrom(next)
    &&& (terms[3] matches SuccessorTerm::Stored(field, kinds) && field@ == "op_lease.admitted_fence"@ && stored_fence_kinds_rule(true, kinds@))
    &&& terms[4] == SuccessorTerm::<I>::FirstFence(next)
    &&& (terms[5] matches SuccessorTerm::Status(states) && states@.len() == 3
        && states@[0]@ == "pausing"@ && states@[1]@ == "paused"@ && states@[2]@ == "active"@)
    &&& (terms[6] matches SuccessorTerm::Object(field) && field@ == "op_image_update_result.recovery_pause"@)
    &&& (terms[7] matches SuccessorTerm::Stored(field, kinds) && field@ == "op_image_update_result.recovery_pause.notice"@
        && kinds@.len() == 2 && kinds@[0]@ == "string"@ && kinds@[1]@ == "null"@)
    &&& (expected matches Some(pause) ==> terms[8] == SuccessorTerm::Pause(pause))
}

/// Every result by which a Pause names its update.
pub open spec fn handoff_result(rolled_back: bool, name: Seq<char>) -> bool {
    ||| name == "operation_id"@ || name == "origin_fence"@ || name == "write_fence"@ || name == "owner_epoch"@
    ||| name == "target_deadline_at_ms"@ || name == "generation"@
    ||| name == "runtime_id"@ || name == "boot_id"@
    ||| name == "dispatch_sha256"@ || name == "receipt_sha256"@
    ||| name == "rollback"@ || name == "recovery_pause"@
    ||| rolled_back && (name == "recovery_rollback_cause"@ || name == "recovery_rollback_proof"@)
}

pub open spec fn handoff_results_rule(rolled_back: bool, names: Seq<&'static str>) -> bool {
    forall|name: Seq<char>| #[trigger] named_kind(names, name) <==> handoff_result(rolled_back, name)
}

/// The names that the production body lists.
spec fn handoff_results_listed(rolled_back: bool, names: Seq<&'static str>) -> bool {
    &&& names.len() == (if rolled_back { 14int } else { 12int })
    &&& names[0]@ == "operation_id"@ && names[1]@ == "origin_fence"@ && names[2]@ == "write_fence"@ && names[3]@ == "owner_epoch"@
    &&& names[4]@ == "target_deadline_at_ms"@ && names[5]@ == "generation"@
    &&& names[6]@ == "runtime_id"@ && names[7]@ == "boot_id"@
    &&& names[8]@ == "dispatch_sha256"@ && names[9]@ == "receipt_sha256"@
    &&& names[10]@ == "rollback"@ && names[11]@ == "recovery_pause"@
    &&& rolled_back ==> names[12]@ == "recovery_rollback_cause"@ && names[13]@ == "recovery_rollback_proof"@
}

/// The comparison of the result with this name gave this answer.
#[verifier::prophetic]
pub open spec fn answered<F: Fn(&'static str) -> bool>(stored: F, name: Seq<char>, answer: bool) -> bool {
    exists|field: &'static str| field@ == name && #[trigger] stored.ensures((field,), answer)
}

/// Each result is either the stored one or not.
#[verifier::prophetic]
pub open spec fn one_answer<F: Fn(&'static str) -> bool>(stored: F) -> bool {
    forall|name: Seq<char>| !(#[trigger] answered(stored, name, true) && #[trigger] answered(stored, name, false))
}

#[verifier::prophetic]
pub open spec fn pause_follows_rule<F: Fn(&'static str) -> bool>(
    prepared: &UpdateWrite<'_>, named: &UpdateWrite<'_>, rolled_back: bool, stored: F, follows: bool,
) -> bool {
    let same = prepared.resource_id@ == named.resource_id@ && prepared.fence == named.fence;
    if follows {
        same && forall|name: Seq<char>| #[trigger] handoff_result(rolled_back, name) ==> answered(stored, name, true)
    } else {
        !same || exists|name: Seq<char>| #[trigger] handoff_result(rolled_back, name) && answered(stored, name, false)
    }
}

} // verus!
