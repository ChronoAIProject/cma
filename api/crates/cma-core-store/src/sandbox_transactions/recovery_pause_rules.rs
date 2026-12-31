//! Decide which stored Pause continues one published image update.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("recovery_pause_rules_spec.rs");

/// The BSON type of one compared value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    Double,
    String,
    Array,
    Document,
    Boolean,
    Null,
    RegularExpression,
    JavaScriptCode,
    JavaScriptCodeWithScope,
    Int32,
    Int64,
    Timestamp,
    Binary,
    ObjectId,
    DateTime,
    Symbol,
    Decimal128,
    Undefined,
    MaxKey,
    MinKey,
    DbPointer,
}

/// Rule — MongoDB compares numbers across their types, so a 64-bit literal also needs a stored integer. Every other literal is only compared.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures literal_integer_rule(literal, needed)))]
pub fn literal_needs_integer(literal: LiteralKind) -> bool {
    matches!(literal, LiteralKind::Int64)
}

/// One condition on the lease and the Pause that the row stores.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SuccessorTerm<I> {
    /// The field is a document.
    Object(&'static str),
    /// The field has one of these stored types.
    Stored(&'static str, Vec<&'static str>),
    /// The current fence is at least the first fence of the Pause.
    FenceFrom(i64),
    /// The first fence of the lease is this one. Before a takeover that is its current fence.
    FirstFence(i64),
    /// The Sandbox has one of these states.
    Status(Vec<&'static str>),
    /// The row records exactly this Pause.
    Pause(I),
}

/// Rule — The Pause began at the next fence and may since have been renewed or taken over. It is pausing, paused or active again, and a named Pause must be recorded in full.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures successor_terms_rule(next, expected, terms@)))]
pub fn successor_terms<I>(next: i64, expected: Option<I>) -> Vec<SuccessorTerm<I>> {
    let mut terms = Vec::new();
    terms.push(SuccessorTerm::Object("op_lease"));
    terms.push(SuccessorTerm::Stored("op_lease.op_fence", integer(false)));
    terms.push(SuccessorTerm::FenceFrom(next));
    terms.push(SuccessorTerm::Stored(
        "op_lease.admitted_fence",
        integer(true),
    ));
    terms.push(SuccessorTerm::FirstFence(next));
    let mut states = Vec::new();
    states.push("pausing");
    states.push("paused");
    states.push("active");
    terms.push(SuccessorTerm::Status(states));
    terms.push(SuccessorTerm::Object(
        "op_image_update_result.recovery_pause",
    ));
    let mut notice = Vec::new();
    notice.push("string");
    notice.push("null");
    terms.push(SuccessorTerm::Stored(
        "op_image_update_result.recovery_pause.notice",
        notice,
    ));
    if let Some(expected) = expected {
        terms.push(SuccessorTerm::Pause(expected));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn successor_terms_mean<I>(next: i64, expected: Option<I>, terms: Seq<SuccessorTerm<I>>)
            ensures successor_terms_listed(next, expected, terms) ==> successor_terms_rule(next, expected, terms),
        {
            if successor_terms_listed(next, expected, terms) {
                assert forall|row: SuccessorRow<I>| #[trigger] all_hold(terms, row) <==> pause_continues(next, expected, row) by {
                    let states = match terms[5] { SuccessorTerm::Status(states) => states, _ => arbitrary() };
                    let notice = match terms[7] { SuccessorTerm::Stored(_, kinds) => kinds, _ => arbitrary() };
                    assert(named_kind(states@, row.status) <==> row.status == "pausing"@ || row.status == "paused"@ || row.status == "active"@) by {
                        assert(states@[0]@ == "pausing"@ && states@[1]@ == "paused"@ && states@[2]@ == "active"@);
                    }
                    let kind = (row.kind)("op_image_update_result.recovery_pause.notice"@);
                    assert(named_kind(notice@, kind) <==> kind == "string"@ || kind == "null"@) by {
                        assert(notice@[0]@ == "string"@ && notice@[1]@ == "null"@);
                    }
                    if all_hold(terms, row) {
                        assert(term_holds(terms[0], row) && term_holds(terms[1], row) && term_holds(terms[2], row) && term_holds(terms[3], row));
                        assert(term_holds(terms[4], row) && term_holds(terms[5], row) && term_holds(terms[6], row) && term_holds(terms[7], row));
                        if expected is Some { assert(term_holds(terms[8], row)); }
                    }
                }
            }
        }

        successor_terms_mean(next, expected, terms@);
    }
    terms
}

/// Rule — A stored fence is an integer of either width. An optional one may also be missing or null.
#[cfg_attr(verus_keep_ghost, verus_spec(kinds => ensures stored_fence_kinds_rule(optional, kinds@)))]
pub fn integer(optional: bool) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    if optional {
        kinds.push("missing");
        kinds.push("null");
    }
    kinds.push("int");
    kinds.push("long");
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn stored_fence_kinds_mean(optional: bool, kinds: Seq<&'static str>)
            ensures fence_kinds_listed(optional, kinds) ==> stored_fence_kinds_rule(optional, kinds),
        {
        }

        stored_fence_kinds_mean(optional, kinds@);
    }
    kinds
}

/// Rule — A Pause names every result by which its update is known, both rollback records after a rollback, and the whole recorded Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures handoff_results_rule(rolled_back, names@)))]
pub fn handoff_results(rolled_back: bool) -> Vec<&'static str> {
    let mut names = Vec::new();
    names.push("operation_id");
    names.push("origin_fence");
    names.push("write_fence");
    names.push("owner_epoch");
    names.push("target_deadline_at_ms");
    names.push("generation");
    names.push("runtime_id");
    names.push("boot_id");
    names.push("dispatch_sha256");
    names.push("receipt_sha256");
    names.push("rollback");
    names.push("recovery_pause");
    if rolled_back {
        names.push("recovery_rollback_cause");
        names.push("recovery_rollback_proof");
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn handoff_results_mean(rolled_back: bool, names: Seq<&'static str>)
            ensures handoff_results_listed(rolled_back, names) ==> handoff_results_rule(rolled_back, names),
        {
        }

        handoff_results_mean(rolled_back, names@);
    }
    names
}

/// The Sandbox and the fence of one image update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UpdateWrite<'a> {
    pub resource_id: &'a str,
    pub fence: u64,
}

/// Rule — A Pause follows a prepared update only when it names the same Sandbox and fence and each of its results is the one that this update stores.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires forall|field: &'static str| stored.requires((field,)), one_answer(stored),
    ensures pause_follows_rule(prepared, named, rolled_back, stored, follows)
))]
pub fn pause_follows_update(
    prepared: &UpdateWrite<'_>,
    named: &UpdateWrite<'_>,
    rolled_back: bool,
    stored: impl Fn(&'static str) -> bool,
) -> bool {
    if prepared.resource_id != named.resource_id || prepared.fence != named.fence {
        return false;
    }
    let names = handoff_results(rolled_back);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= names.len(), handoff_results_rule(rolled_back, names@),
            forall|field: &'static str| stored.requires((field,)),
            forall|i: int| 0 <= i < index ==> stored.ensures((#[trigger] names@[i],), true),
        decreases names.len() - index,
    ))]
    while index < names.len() {
        let name = names[index];
        if !stored(name) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(named_kind(names@, name@));
                assert(answered(stored, name@, false));
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|name: Seq<char>| #[trigger] handoff_result(rolled_back, name) implies answered(stored, name, true) by {
            assert(named_kind(names@, name));
            let i = choose|i: int| 0 <= i < names@.len() && #[trigger] names@[i]@ == name;
            assert(stored.ensures((names@[i],), true));
        }
    }
    true
}
