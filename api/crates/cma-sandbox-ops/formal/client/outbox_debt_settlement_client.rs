use cma_sandbox_ops::outbox_debt_settlement_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementPlanLink;
use cma_types::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {
pub fn check_debt_is_settled_rule() {
    let settled = debt_is_settled(OutboxStatus::Settled);
    assert(settled);
    let dead = debt_is_settled(OutboxStatus::DeadLetter);
    assert(!dead); // checks debt_is_settled_rule with outbox_debt_settlement_client::check_debt_is_settled_rule in outbox_debt_settlement::debt_is_settled_rule
}
pub fn check_same_debt_kind_rule(kind: CompensationDebtKind) {
    let same = same_debt_kind(kind, kind);
    assert(same);
    let other = same_debt_kind(CompensationDebtKind::CredentialRevoke, CompensationDebtKind::ChannelUnbind);
    assert(!other); // checks same_debt_kind_rule with outbox_debt_settlement_client::check_same_debt_kind_rule in outbox_debt_settlement::same_debt_kind_rule
}
pub fn check_debt_reference_fence_rule(fence: u64) {
    let same = debt_reference_fence(fence, fence);
    assert(same);
    let other = debt_reference_fence(7, 8);
    assert(!other); // checks debt_reference_fence_rule with outbox_debt_settlement_client::check_debt_reference_fence_rule in outbox_debt_settlement::debt_reference_fence_rule
}
pub fn check_preemption_names_rule(guard: RetirementPlanLink<'_>, operation: &str) {
    let retirement = RetirementPlanLink { operation, fence: 9 };
    let exact = preemption_names(guard, guard, retirement, retirement);
    assert(exact);
    let later = RetirementPlanLink { operation, fence: 10 };
    let other = preemption_names(guard, guard, later, retirement);
    assert(!other); // checks preemption_names_rule with outbox_debt_settlement_client::check_preemption_names_rule in outbox_debt_settlement::preemption_names_rule
}
pub fn check_reserved_debt_rule(sandbox: &str, owner: &str) {
    let expected = ReservedDebt { kind: CompensationDebtKind::HomeStorageRelease, fence: 8, sandbox, owner };
    let proved = reserved_debt(false, expected, expected);
    assert(proved);
    let moved = reserved_debt(false, ReservedDebt { kind: CompensationDebtKind::HomeStorageRelease, fence: 9, sandbox, owner }, expected);
    let native = reserved_debt(true, expected, expected);
    assert(!native && !moved); // checks reserved_debt_rule with outbox_debt_settlement_client::check_reserved_debt_rule in outbox_debt_settlement::reserved_debt_rule
}
pub fn check_reservations_complete_rule() {
    let all = reservations_complete(2, 8, 10);
    let none = reservations_complete(0, 8, 8);
    assert(all && none);
    let short = reservations_complete(1, 8, 10);
    let behind = reservations_complete(0, 9, 8);
    assert(!short && !behind); // checks reservations_complete_rule with outbox_debt_settlement_client::check_reservations_complete_rule in outbox_debt_settlement::reservations_complete_rule
}
pub fn check_external_settlement_rule(settlement: &str) {
    let paid = external_settlement(settlement, ExternalEvidence::Home(Some(HomeFinality { evidence: settlement, valid: true })));
    let plain = external_settlement(settlement, ExternalEvidence::Other { reservation: false, group: false });
    assert(paid && plain);
    let mixed = external_settlement(settlement, ExternalEvidence::Other { reservation: true, group: false });
    let invalid = external_settlement(settlement, ExternalEvidence::Home(Some(HomeFinality { evidence: settlement, valid: false })));
    assert(!invalid && !mixed); // checks external_settlement_rule with outbox_debt_settlement_client::check_external_settlement_rule in outbox_debt_settlement::external_settlement_rule
}
pub fn check_undispatched_guard_settles_rule(link: RetirementPlanLink<'_>, operation: &str) {
    let credential = CompensationDebtKind::CredentialRevoke;
    let alone = undispatched_guard_settles(credential, true, false, None, 7, Some(link));
    assert(alone);
    let recorded = undispatched_guard_settles(credential, true, true, None, 7, None);
    let later = RetirementPlanLink { operation, fence: 8 };
    let same = undispatched_guard_settles(credential, true, false, Some(later), 7, Some(later));
    assert(same);
    let early = undispatched_guard_settles(credential, true, false, Some(later), 8, None);
    assert(!early && !recorded); // checks undispatched_guard_settles_rule with outbox_debt_settlement_client::check_undispatched_guard_settles_rule in outbox_debt_settlement::undispatched_guard_settles_rule
}
pub fn check_debt_successor_rule(destination: DebtDestination<'_>) {
    let open = debt_successor(destination.link, destination, None);
    let same = debt_successor(destination.link, destination, Some(destination));
    assert(open && same);
    let other = RetirementPlanLink { operation: destination.link.operation, fence: if destination.link.fence == 0 { 1 } else { 0 } };
    let foreign = debt_successor(other, destination, None);
    assert(!foreign); // checks debt_successor_rule with outbox_debt_settlement_client::check_debt_successor_rule in outbox_debt_settlement::debt_successor_rule
}
pub fn check_no_effect_proof_rule(claim: NoEffectClaim<'_>) {
    let none: [NoEffectClaim<'_>; 0] = [];
    let missing = no_effect_proof(&none, claim);
    assert(missing is Missing);
    let one = [claim];
    let proved = no_effect_proof(&one, claim);
    proof {
        assert(one@[0] == claim);
        if proved is Unresolved { assert(only_claim_of_kind(one@, claim.kind, 0)); }
    }
    assert(proved is Proved);
    let two = [claim, claim];
    let doubled = no_effect_proof(&two, claim);
    proof { assert(two@[0] == claim && two@[1] == claim); }
    assert(doubled is Unresolved); // checks no_effect_proof_rule with outbox_debt_settlement_client::check_no_effect_proof_rule in outbox_debt_settlement::no_effect_proof_rule
}
}
