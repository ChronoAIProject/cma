verus! {

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<D, F: FnOnce(&D, &D) -> bool>(same: F, left: &D, right: &D) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

pub open spec fn first_credential_rule<C, P>(credential: &FirstCredential<'_, C, P>, open: bool) -> bool {
    open <==> {
        &&& credential.sandbox@ == credential.claimed_sandbox@
        &&& credential.owner is Managed || credential.owner is ManagedConnection
        &&& credential.generation == 0
        &&& credential.current is None && credential.pending is None
    }
}

/// The issuance that this operation recorded and that nobody answered.
pub open spec fn recorded_mint(mint: &LostMint<'_, '_>) -> bool {
    &&& mint.issued_sandbox@ == mint.sandbox@ && mint.issued_owner@ == mint.owner@
    &&& mint.issued_operation@ == mint.operation@ && mint.generation == 1
    &&& mint.issued_fence == mint.admitted_fence && mint.holder@.len() > 0
    &&& mint.state is Unknown
}

/// A predecessor's issuance is lost only to a later claim by another member.
pub open spec fn mint_is_lost(mint: &LostMint<'_, '_>) -> bool {
    &&& recorded_mint(mint)
    &&& mint.lost is Settled || (mint.claimed_fence > mint.issued_fence && mint.holder@ != mint.member@)
}

pub open spec fn lost_mint_rule(mint: &LostMint<'_, '_>, request: Option<(&str, &str)>) -> bool {
    &&& mint_is_lost(mint) ==> request == mint.prepared
    &&& !mint_is_lost(mint) ==> request is None
}

pub open spec fn named_guard_rule(stored: Option<&str>, guard: &str, named: bool) -> bool {
    named <==> stored is Some && stored->0@ == guard@
}

pub open spec fn waiting_guard_rule(guard: &MintGuard<'_>, waits: bool) -> bool {
    waits <==> {
        &&& guard.status is Some && guard.status->0@ == "guard_pending"@
        &&& !guard.resolved
        &&& guard.prepared is Some && (guard.prepared->0).0@ == guard.requested.0@ && (guard.prepared->0).1@ == guard.requested.1@
    }
}

/// The guard that the recorded holder reserved within this operation.
pub open spec fn reserved_guard(mint: &MintIssuer<'_>) -> bool {
    &&& mint.issuer is Some && mint.issuer->0@.len() > 0 && mint.issuer->0@ == mint.holder@
    &&& mint.fence is Some && mint.admitted_fence <= mint.fence->0 && mint.fence->0 <= mint.claimed_fence
}

pub open spec fn mint_issuer_rule(mint: &MintIssuer<'_>, held: bool) -> bool {
    &&& mint.lost is Settled ==> (held <==> reserved_guard(mint))
    &&& mint.lost is Predecessor ==> (held <==> reserved_guard(mint) && mint.issuer->0@ != mint.member@ && mint.fence->0 != mint.claimed_fence)
}

pub open spec fn unstored_credential_rule<D>(credential: Option<&D>, lost: bool) -> bool {
    lost <==> credential is None
}

pub open spec fn stored_text(stored: Option<&str>, expected: Seq<char>) -> bool {
    stored is Some && stored->0@ == expected
}

pub open spec fn debt_text_rule(stored: Option<&str>, expected: &str, same: bool) -> bool {
    same <==> stored_text(stored, expected@)
}

/// Every text and number of the row belongs to this debt.
pub open spec fn debt_is_named<D, G>(row: &DebtIdentity<'_, D, G>, debt: &MintDebt<'_, D, G>) -> bool {
    &&& stored_text(row.id, debt.key@) && stored_text(row.debt_key, debt.key@)
    &&& stored_text(row.kind, "credential_revoke"@) && stored_text(row.status, "settled"@)
    &&& stored_text(row.sandbox, debt.sandbox@) && stored_text(row.owner, debt.owner@)
    &&& stored_text(row.resource_kind, "sandbox"@) && stored_text(row.resource, debt.sandbox@)
    &&& row.fence == Some(debt.fence) && row.shard == Some(debt.shard)
}

#[verifier::prophetic]
pub open spec fn settled_debt_rule<D, G, F: FnOnce(&D, &D) -> bool, N: FnOnce(&G, &G) -> bool>(
    row: &DebtIdentity<'_, D, G>, debt: &MintDebt<'_, D, G>, same: F, same_guard: N, own: bool,
) -> bool {
    own <==> {
        &&& debt_is_named(row, debt)
        &&& row.payload is Some && same.ensures((row.payload->0, debt.payload), true)
        &&& row.source_guard is Some && same_guard.ensures((row.source_guard->0, debt.source_guard), true)
        &&& !row.has_resolution && !row.has_prepared && !row.has_successor && !row.has_claim
    }
}

pub open spec fn positive(value: Option<i64>) -> bool {
    value is Some && value->0 > 0
}

pub open spec fn debt_number_rule(value: Option<i64>, above: bool) -> bool {
    above <==> positive(value)
}

pub open spec fn settled_mint_work_rule(work: &SettledWork<'_>, complete: bool) -> bool {
    complete <==> {
        &&& work.operation is Some && work.operation->0@.len() > 0 && work.derived@ == work.issued@
        &&& positive(work.attempts) && positive(work.created_at_ms) && positive(work.next_attempt_at_ms)
        &&& work.settlement is Some && work.settlement->0.fields == 2 && positive(work.settlement->0.at_ms)
        &&& work.settlement->0.evidence is Some && (work.settlement->0.evidence->0).0@.len() > 0 && (work.settlement->0.evidence->0).1 <= 256
    }
}

#[verifier::prophetic]
pub open spec fn mint_records_rule<F: FnOnce() -> bool>(first: bool, second: F, proved: bool) -> bool {
    if first { second.ensures((), proved) } else { !proved }
}

/// The second record has one judgement, and only when the first one agrees.
#[verifier::prophetic]
pub open spec fn mint_records_answers<F: FnOnce() -> bool>(first: bool, second: F) -> bool {
    first ==> crate::rules::answers_one_result(second)
}

} // verus!
