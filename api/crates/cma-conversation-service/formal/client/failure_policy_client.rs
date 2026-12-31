use cma_conversation_service::failure_policy::*;
use cma_sandbox_domain::agent_access_records::CommandAuthorizationError;
use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_failure_code::CommandFailureCode;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_sandbox_domain::readiness::LineageReadiness;

verus! {

pub fn capacity_is_terminal_and_budget_payload_survives(reason: u16) {
    let budget = operation_failure(OperationFailure::Budget(reason));
    let capacity = operation_failure::<u16>(OperationFailure::CapacityUnavailable);
    let attachment = operation_failure::<u16>(OperationFailure::AttachmentUnavailable);
    let live = operation_failure::<u16>(OperationFailure::StatusConflict { live: true });
    assert((match budget { AttemptFailure::Reject(CommandRefusal::Budget(observed)) => observed == reason, _ => false }) && (match capacity { AttemptFailure::Reject(CommandRefusal::SessionCapacity) => true, _ => false }) && attachment is RetryAttachment && live is Retry); // checks operation_failure_rule with capacity_is_terminal_and_budget_payload_survives in failure_policies_preserve_refusals_and_retries
}

pub fn command_custody_preserves_renewal_and_refusal() {
    let revoked = project_custody_failure(&CommandAuthorizationError::Revoked);
    let unavailable = project_custody_failure(&CommandAuthorizationError::Unavailable);
    let renewal = project_custody_failure(&CommandAuthorizationError::RenewalRequired);
    assert(revoked is Revoked && unavailable is Unavailable && renewal is RenewalRequired); // checks command_custody_failure_rule with command_custody_preserves_renewal_and_refusal in command_custody_keeps_all_three_error_variants
}

pub fn transient_authority_revalidation_is_a_retry(observed: AuthorityFailure) {
    let arbitrary = authority_failure(observed);
    let revalidation = authority_failure(AuthorityFailure::AccessRevalidationRequired);
    let revoked = authority_failure(AuthorityFailure::Custody(CustodyFailure::Revoked));
    let missing = authority_failure(AuthorityFailure::StoreTargetMissing);
    let renewable = authority_failure(AuthorityFailure::Custody(CustodyFailure::RenewalRequired));
    assert((arbitrary is AgentUnavailable ==> observed is AccessTargetMissing || observed is StoreTargetMissing) && revalidation is Retry && renewable is Retry && revoked is AuthorityRevoked && missing is AgentUnavailable); // checks authority_failure_rule with transient_authority_revalidation_is_a_retry in failure_policies_preserve_refusals_and_retries
}

pub fn custody_diagnostics_retain_transient_reason() {
    let absent = custody_label(CustodyFailure::Unavailable);
    let renewal = custody_label(CustodyFailure::RenewalRequired);
    let revoked = custody_label(CustodyFailure::Revoked);
    assert(absent@ == "custody_unavailable"@ && renewal@ == "custody_renewal_required"@ && revoked@ == "custody_revoked"@); // checks custody_label_rule with custody_diagnostics_retain_transient_reason in failure_policies_preserve_refusals_and_retries
}

pub fn revival_guard_preserves_missing_revoked_and_transient() {
    let missing = revival_guard_plan(false, None);
    let revoked = revival_guard_plan(true, Some(CustodyFailure::Revoked));
    let unavailable = revival_guard_plan(true, Some(CustodyFailure::Unavailable));
    let current = revival_guard_plan(true, None);
    assert(missing is AuthorityRevoked && revoked is AgentUnavailable && unavailable is AuthorityUnavailable && current is Continue); // checks revival_guard_rule with revival_guard_preserves_missing_revoked_and_transient in failure_policies_preserve_refusals_and_retries
}

pub fn revival_source_preserves_guard_and_ordinary_admission(continuation: bool, guard: Option<u32>) {
    let missing = revival_source_route::<u32>(true, None);
    assert(missing is MissingGuard); // checks revival_source_route_rule with revival_source_preserves_guard_and_ordinary_admission in revival_source_uses_only_the_original_continuation_guard
    let ordinary = revival_source_route(false, Some(37u32));
    assert(ordinary is Ordinary);
    let existing = revival_source_route(true, Some(41u32));
    assert(existing == RevivalSourceRoute::Check(41));
    let selected = revival_source_route(continuation, guard);
    if let RevivalSourceRoute::Check(source) = selected {
        assert(continuation && guard == Some(source));
    }
}

pub fn invalid_command_precedes_a_changed_claim(valid: bool, awaiting: bool, expired: bool) {
    let arbitrary = preparation_gate(valid, awaiting, expired);
    let invalid = preparation_gate(false, false, true);
    let elapsed = preparation_gate(true, true, true);
    let fresh = preparation_gate(true, true, false);
    assert((arbitrary is Authorize ==> valid && awaiting && !expired) && invalid is InvalidCommand && elapsed is ClaimChanged && fresh is Authorize); // checks preparation_gate_rule with invalid_command_precedes_a_changed_claim in failure_policies_preserve_refusals_and_retries
}

pub fn readiness_passes_the_original_rejection(reason: u16) {
    let refused = preparation_readiness_failure(PreparationReadiness::Refused(reason));
    let waiting = preparation_readiness_failure::<u16>(PreparationReadiness::Waiting);
    let retry = preparation_readiness_failure::<u16>(PreparationReadiness::Retry);
    assert((match refused { PreparationFailure::Rejected(observed) => observed == reason, _ => false }) && waiting is StateChanged && retry is AuthorityUnavailable); // checks preparation_readiness_failure_rule with readiness_passes_the_original_rejection in failure_policies_preserve_refusals_and_retries
}

pub fn context_error_retains_budget_and_lifecycle(kind: ContextFailure<u16>, reason: u16) {
    let arbitrary = context_failure(kind);
    let budget = context_failure(ContextFailure::Budget(reason));
    let busy = context_failure::<u16>(ContextFailure::ChangingLifecycle);
    let unavailable = context_failure::<u16>(ContextFailure::DependencyUnavailable);
    assert((arbitrary is StateChanged ==> kind is ChangingLifecycle) && (match budget { PreparationFailure::Rejected(CommandRefusal::Budget(observed)) => observed == reason, _ => false }) && busy is StateChanged && unavailable is DependencyUnavailable); // checks context_failure_rule with context_error_retains_budget_and_lifecycle in failure_policies_preserve_refusals_and_retries
}

pub fn command_refusal_preserves_connections_and_budget(budget: BudgetError) {
    let connections = project_command_refusal(CommandRefusal::Connections);
    assert(connections is ConnectionsRequired); // checks command_refusal_code_rule with command_refusal_preserves_connections_and_budget in command_refusal_keeps_all_exact_failure_codes
    let reset = project_command_refusal(CommandRefusal::ExecutionFailed);
    assert(reset is ExecutionFailed);
    let refused = project_command_refusal(CommandRefusal::Budget(budget));
    assert((refused is BudgetUnavailable) <==> budget is InvalidPolicy || budget is Unavailable);
    assert((refused is OwnerBudgetExhausted) <==> budget is OwnerExhausted);
    let capacity = project_command_refusal(CommandRefusal::SessionCapacity);
    assert(capacity is SessionCapacityUnavailable);
}

pub fn preparation_keeps_the_original_failure_kind(code: CommandFailureCode) {
    let copied = project_preparation_failure(PreparationFailure::Rejected(code));
    let dependency = project_preparation_failure(PreparationFailure::DependencyUnavailable);
    assert(copied == CommandPreparationError::Rejected(code) && dependency is DependencyUnavailable); // checks preparation_error_result_rule with preparation_keeps_the_original_failure_kind in preparation_failure_keeps_the_exact_rejection_and_retry_class
    let changed = project_preparation_failure(PreparationFailure::StateChanged);
    assert(changed is StateChanged);
    let unavailable = project_preparation_failure(PreparationFailure::AuthorityUnavailable);
    assert(unavailable is AuthorityUnavailable);
    let refusal = project_preparation_failure(PreparationFailure::Rejected(CommandFailureCode::TargetTurnChanged));
    assert(refusal == CommandPreparationError::Rejected(CommandFailureCode::TargetTurnChanged));
}

pub fn lineage_result_preserves_eligible_waiting_and_terminal_outcomes(observed: LineageReadiness) {
    let result = command_lineage_result(observed);
    let changed = command_lineage_result(LineageReadiness::TargetTurnChanged);
    assert(changed == Err(CommandReadiness::Reject(CommandFailureCode::TargetTurnChanged))); // checks command_lineage_result_rule with lineage_result_preserves_eligible_waiting_and_terminal_outcomes in command_lineage_keeps_wait_and_terminal_reason
    assert(result is Ok <==> observed is Eligible);
    let unavailable = command_lineage_result(LineageReadiness::Unavailable);
    assert(unavailable == Err(CommandReadiness::Reject(CommandFailureCode::AgentUnavailable)));
    let waiting = command_lineage_result(LineageReadiness::WaitingForActiveTurn);
    assert(waiting == Err(CommandReadiness::WaitingForActiveTurn));
    let preparation = command_lineage_result(LineageReadiness::NeedsPreparation);
    assert(preparation == Err(CommandReadiness::NeedsPreparation));
}

} // verus!
