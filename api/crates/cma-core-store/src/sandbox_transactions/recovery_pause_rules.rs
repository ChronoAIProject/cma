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
    ::vstd::prelude::proof! { successor_terms_mean(next, expected, terms@); }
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
    ::vstd::prelude::proof! { stored_fence_kinds_mean(optional, kinds@); }
    kinds
}

/// The Sandbox and the fence of one image update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UpdateWrite<'a> {
    pub resource_id: &'a str,
    pub fence: u64,
}

/// Rule — A Pause follows a prepared update only when it names the same Sandbox and fence and every result that it names is the one this update stores.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires forall|i: int| 0 <= i < results.len() ==> stored.requires((&#[trigger] results[i],)),
    ensures pause_follows_rule(prepared, named, results@, stored, follows)
))]
pub fn pause_follows_update<F>(
    prepared: &UpdateWrite<'_>,
    named: &UpdateWrite<'_>,
    results: &[F],
    stored: impl Fn(&F) -> bool,
) -> bool {
    if prepared.resource_id != named.resource_id
        || prepared.fence != named.fence
        || results.is_empty()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= results.len(), results.len() > 0,
            forall|i: int| 0 <= i < results.len() ==> stored.requires((&#[trigger] results[i],)),
            forall|i: int| 0 <= i < index ==> stored.ensures((&#[trigger] results[i],), true),
        decreases results.len() - index,
    ))]
    while index < results.len() {
        if !stored(&results[index]) {
            return false;
        }
        index += 1;
    }
    true
}
