use cma_core_store::credential_issuance::{admission_rules::*, IssuanceIdentity, IssuanceState};
use cma_core_store::sandbox_transactions::takeover_guards::MintState;
use cma_kit_mongo::{guarded::TransitionOutcome, transactions::CommitResolution};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn check_operation_issues(pending: bool, same: bool) {
    let kind = MajorOpKind::ProvisionSandbox;
    let phase = OpExecPhase::Executing;
    let create = IssuingOperation::Create { kind, phase, same_sandbox: same, pending };
    let first = operation_issues(create, 1);
    let second = operation_issues(create, 2);
    assert(first == (same && !pending) && !second);
    let claimed = operation_issues(IssuingOperation::Create {
        kind: MajorOpKind::ClaimPreparedSandbox, phase, same_sandbox: true, pending: false }, 1);
    let foreign = operation_issues(IssuingOperation::Create {
        kind: MajorOpKind::ReviveSandbox, phase, same_sandbox: true, pending: false }, 1);
    let ended = operation_issues(IssuingOperation::Create {
        kind, phase: OpExecPhase::FencingRollback, same_sandbox: true, pending: false }, 1);
    assert(claimed && !foreign && !ended);
    let revive = MajorOpKind::ReviveSandbox;
    let revived = operation_issues(IssuingOperation::Revive { kind: revive, phase, same_sandbox: same }, 7);
    let rolled_back = operation_issues(IssuingOperation::Revive {
        kind: revive, phase: OpExecPhase::FencingRollback, same_sandbox: true }, 7);
    let other = operation_issues(IssuingOperation::Revive { kind, phase, same_sandbox: true }, 7);
    let maintained = operation_issues(IssuingOperation::Maintenance, 7);
    assert(revived == same && !rolled_back && !other && maintained); // checks operation_issues_rule with check_operation_issues in issuance_admission::only_a_running_operation_issues_its_credential
}

fn check_issuance_admitted(name: &str, other: &str)
    requires other@ != name@,
{
    let request = RequestedIssuance {
        sandboxes: (name, name), owners: (name, name), operations: (name, name), holders: (name, name),
        fences: (4, 4), generations: (2, Some(2)), managed: true, prepared: true, state: IssuanceState::Unknown,
    };
    let admitted = issuance_admitted(request);
    let sandbox = issuance_admitted(RequestedIssuance { sandboxes: (name, other), ..request });
    let owner = issuance_admitted(RequestedIssuance { owners: (name, other), ..request });
    let operation = issuance_admitted(RequestedIssuance { operations: (name, other), ..request });
    assert(admitted && !sandbox && !owner && !operation);
    let holder = issuance_admitted(RequestedIssuance { holders: (name, other), ..request });
    let fence = issuance_admitted(RequestedIssuance { fences: (4, 5), ..request });
    let skipped = issuance_admitted(RequestedIssuance { generations: (2, Some(3)), ..request });
    let last = issuance_admitted(RequestedIssuance { generations: (2, None), ..request });
    assert(!holder && !fence && !skipped && !last);
    let supplied = issuance_admitted(RequestedIssuance { managed: false, ..request });
    let unrecorded = issuance_admitted(RequestedIssuance { prepared: false, ..request });
    let answered = issuance_admitted(RequestedIssuance { state: IssuanceState::Accepted, ..request });
    assert(!supplied && !unrecorded && !answered); // checks issuance_admitted_rule with check_issuance_admitted in issuance_admission::an_admitted_issuance_is_the_next_request_of_its_operation
}

fn check_reserve_step() {
    let accepted = PreviousIssuance {
        same_owner: true, same_operation: false, generation: 1, state: IssuanceState::Accepted, settled: None,
    };
    let unknown = PreviousIssuance { state: IssuanceState::Unknown, ..accepted };
    let replaced = reserve_step(accepted, 1, 2);
    let open = reserve_step(unknown, 1, 2);
    let settled = reserve_step(PreviousIssuance { settled: Some(true), ..unknown }, 1, 2);
    let unsettled = reserve_step(PreviousIssuance { settled: Some(false), ..unknown }, 1, 2);
    assert(replaced is Replace && open is ReadSettlement && settled is Replace && unsettled is Refuse);
    let foreign = reserve_step(PreviousIssuance { same_owner: false, ..accepted }, 1, 2);
    let repeated = reserve_step(PreviousIssuance { same_operation: true, ..accepted }, 1, 2);
    let ahead = reserve_step(PreviousIssuance { generation: 2, ..accepted }, 1, 3);
    let same = reserve_step(accepted, 1, 1);
    assert(foreign is Refuse && repeated is Refuse && ahead is Refuse && same is Refuse); // checks reserve_step_rule with check_reserve_step in issuance_admission::a_previous_issuance_gives_its_place_only_when_it_is_settled
}

fn check_never_issued() {
    let missing = never_issued(false, None);
    let zero = never_issued(true, Some(0));
    let counted = never_issued(true, Some(1));
    let unreadable = never_issued(true, None);
    assert(missing && zero && !counted && !unreadable); // checks never_issued_rule with check_never_issued in issuance_admission::only_an_empty_counter_proves_that_nothing_was_issued
}

fn check_issuance_written() {
    let one = issuance_written(1, false);
    let inserted = issuance_written(0, true);
    let none = issuance_written(0, false);
    let two = issuance_written(2, false);
    assert(one && inserted && !none && !two); // checks issuance_written_rule with check_issuance_written in issuance_admission::an_issuance_is_written_on_one_row
}

fn check_mint_guard_request(identity: &IssuanceIdentity) {
    let other = mint_guard_request(false, identity);
    assert(other is NotNeeded);
    let guard = mint_guard_request(true, identity);
    assert(guard is Unrecorded <==> identity is LegacyUnobserved);
    assert(guard is Reserve <==> identity is Prepared);
    if let (MintGuardRequest::Reserve { provider_identity, request_digest }, IssuanceIdentity::Prepared {
        provider_identity: provider, request_digest: request }) = (guard, identity) {
        assert(*provider_identity == *provider && *request_digest == *request); // checks mint_guard_request_rule with check_mint_guard_request in issuance_admission::only_a_create_reserves_a_guard
    }
}

fn check_recorded_mint_state() {
    let unknown = recorded_mint_state(IssuanceState::Unknown);
    let accepted = recorded_mint_state(IssuanceState::Accepted);
    assert(unknown == MintState::Unknown && accepted == MintState::Accepted); // checks recorded_mint_state_rule with check_recorded_mint_state in issuance_admission::an_issuance_keeps_its_request_and_state
}

fn check_credential_accepted(name: &str, other: &str)
    requires other@ != name@,
{
    let credential = AcceptedCredential {
        sandboxes: (name, name), owners: (name, name), generations: (2, 2), managed: true, fits_connection: true,
    };
    let accepted = credential_accepted(credential);
    let sandbox = credential_accepted(AcceptedCredential { sandboxes: (name, other), ..credential });
    let owner = credential_accepted(AcceptedCredential { owners: (name, other), ..credential });
    assert(accepted && !sandbox && !owner);
    let generation = credential_accepted(AcceptedCredential { generations: (2, 3), ..credential });
    let supplied = credential_accepted(AcceptedCredential { managed: false, ..credential });
    let rerouted = credential_accepted(AcceptedCredential { fits_connection: false, ..credential });
    assert(!generation && !supplied && !rerouted); // checks credential_accepted_rule with check_credential_accepted in issuance_admission::an_issuance_accepts_only_its_own_credential
}

fn check_parent_staged(reserves: bool) {
    let held = parent_staged(reserves, TransitionOutcome::Applied);
    let request = parent_staged(true, TransitionOutcome::StaleFence);
    let result = parent_staged(false, TransitionOutcome::Superseded);
    assert(held is Written && request is AuthorityLost && result is Refused); // checks parent_staged_rule with check_parent_staged in issuance_admission::a_lost_sandbox_is_an_error_only_before_the_mint
}

type End = IssuanceEnd<u16, u32>;
type Next = IssuanceNext<u16, u32>;

fn check_issuance_next(refusal: u16, error: u32) {
    let refused = issuance_next(End::Refused { unaborted: None });
    let open = issuance_next(End::Refused { unaborted: Some(error) });
    let custody = issuance_next(End::Custody(refusal));
    assert(refused == Next::Answer(false) && open == Next::Unavailable(error) && custody == Next::Refuse(refusal));
    let again = issuance_next(End::Driver { transient: true, error });
    let broken = issuance_next(End::Driver { transient: false, error });
    assert(again == Next::Again(error) && broken == Next::Unavailable(error));
    let written = issuance_next(End::Sent(CommitResolution::Committed));
    let retry = issuance_next(End::Sent(CommitResolution::Retry(error)));
    let failed = issuance_next(End::Sent(CommitResolution::Failed(error)));
    assert(written == Next::Answer(true) && retry == Next::Again(error) && failed == Next::Unavailable(error));
    let unknown = issuance_next(End::Sent(CommitResolution::Unknown(error)));
    assert(unknown == Next::Unavailable(error)); // checks issuance_next_rule with check_issuance_next in issuance_admission::an_unknown_commit_is_never_written_again
}

type DispatchAnswer = MintDispatch<u32, u16>;
type DispatchAdmission = MintDispatchAdmission<u32, u16>;

fn check_mint_dispatch_admission(driver: u32, store: u16) {
    let reserved = mint_dispatch_admission(DispatchAnswer::Reserved);
    let existing = mint_dispatch_admission(DispatchAnswer::Existing);
    let stale = mint_dispatch_admission(DispatchAnswer::StaleFence);
    let superseded = mint_dispatch_admission(DispatchAnswer::Superseded);
    let failed = mint_dispatch_admission(DispatchAnswer::Driver(driver));
    let unavailable = mint_dispatch_admission(DispatchAnswer::Unavailable(store));
    assert(existing is Refused && stale is Refused && superseded is Refused);
    assert(failed == DispatchAdmission::Driver(driver) && unavailable == DispatchAdmission::Unavailable(store));
    assert(reserved is Admitted); // checks mint_dispatch_admission_rule with check_mint_dispatch_admission in issuance_admission::only_a_free_guard_admits_the_request
}

}
