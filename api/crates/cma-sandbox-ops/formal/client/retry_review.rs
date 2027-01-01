use cma_sandbox_ops::agent_worker::attempt_timing::ScheduleOutcome;
use cma_sandbox_ops::retry_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_reported_retry_attempts_rule(attempts: u32) {
    let reported = reported_retry_attempts(attempts);
    assert(attempts == u32::MAX ==> reported == u32::MAX);
    assert(attempts < u32::MAX ==> reported as int == attempts as int + 1); // checks reported_retry_attempts_rule with retry_review::check_reported_retry_attempts_rule in retry_review::reported_retry_attempts_rule
    let first = reported_retry_attempts(0);
    assert(first == 1);
    let last_increment = reported_retry_attempts(4_294_967_294);
    assert(last_increment == 4_294_967_295);
    let capped = reported_retry_attempts(4_294_967_295);
    assert(capped == 4_294_967_295);
}


pub fn check_retry_publication_rule() {
    let deferred = retry_publication(false);
    let parked = retry_publication(true);
    assert(!deferred.1 && deferred.0@ == "false"@);
    assert(parked.1 && parked.0@ == "true"@); // checks retry_publication_rule with retry_review::check_retry_publication_rule in retry_review::reported_retry_attempts_rule
}

pub fn check_removal_delay_rule(base: u128, attempts: u32) {
    let delay = removal_delay_nanos(base, attempts);
    assert(delay >= base);
    let first = removal_delay_nanos(30_000_000_000, 0);
    assert(first == 30_000_000_000);
    let fourth = removal_delay_nanos(10_000_000_000, 4);
    assert(fourth == 160_000_000_000); // checks removal_delay_rule with retry_review::check_removal_delay_rule in retry_review::removal_delay_rule
    let capped = removal_delay_nanos(30_000_000_000, u32::MAX);
    assert(capped == 300_000_000_000);
}
pub fn check_retry_minimum_rule(base: u128, attempts: u32) {
    let result = retry_minimum(base, attempts, true, true);
    assert(result >= 30_000_000_000 && result >= base);
    let held = retry_minimum(1_000_000_000, 0, true, true);
    assert(held == 30_000_000_000); // checks retry_minimum_rule with retry_review::check_retry_minimum_rule in retry_review::retry_minimum_rule
    let normal = retry_minimum(1_000_000_000, 9, false, false);
    assert(normal == 1_000_000_000);
}
pub fn check_apply_retry_floor_rule(floor: u128, proposed: Option<(u128,bool)>) {
    let decision = apply_retry_floor(floor, proposed);
    assert(decision.0 >= floor);
    let held = apply_retry_floor(30, Some((1, true)));
    assert(held == (30, true)); // checks apply_retry_floor_rule with retry_review::check_apply_retry_floor_rule in retry_review::apply_retry_floor_rule
    let disabled = apply_retry_floor(30, None);
    assert(disabled == (30, false));
}
pub fn check_waiting_failure_rule(class: &str) {
    let result = waiting_failure(class);
    assert(result ==> class@ == "agent_parent_not_ready"@);
    let waiting = waiting_failure("agent_parent_not_ready");
    assert(waiting); // checks waiting_failure_rule with retry_review::check_waiting_failure_rule in retry_review::waiting_failure_rule
    let refused = waiting_failure("agent_runtime_unavailable");
    assert(!refused);
}
pub fn check_manual_hold_rule(reason: &str, churn: bool) {
    let result = manual_hold(reason, churn);
    assert(result ==> reason@ == "raced"@ && churn);
    let allowed = manual_hold("raced", true);
    assert(allowed);
    let refused = manual_hold("raced", false);
    assert(!refused); // checks manual_hold_rule with retry_review::check_manual_hold_rule in retry_review::manual_hold_rule
}
pub fn check_diagnostic_identity_rule(bytes: usize, limit: usize, control_free: bool) {
    let result = diagnostic_identity(bytes, limit, control_free);
    assert(result ==> 1 <= bytes <= limit);
    let allowed = diagnostic_identity(512, 512, true);
    assert(allowed);
    let refused = diagnostic_identity(512, 512, false);
    assert(!refused); // checks diagnostic_identity_rule with retry_review::check_diagnostic_identity_rule in retry_review::diagnostic_identity_rule
}
pub fn check_workspace_wait_retry_rule(prior: Option<u64>, candidate: u64) {
    let result = workspace_wait_retry(prior, candidate);
    assert(result.is_some() ==> prior.is_none() && result.unwrap() == candidate);
    let allowed = workspace_wait_retry(None, 7);
    assert(allowed == Some(7));
    let refused = workspace_wait_retry(Some(5), 7);
    assert(refused.is_none()); // checks workspace_wait_retry_rule with retry_review::check_workspace_wait_retry_rule in retry_review::workspace_wait_retry_rule
}
pub fn check_workspace_wait_read_rule(revision: Option<u64>, continuation: u8) {
    let result = workspace_wait_read(revision, continuation);
    assert(result.is_some() ==> continuation == 0);
    let allowed = workspace_wait_read(Some(8), 0);
    assert(allowed == Some(8));
    let refused = workspace_wait_read(Some(8), 1);
    assert(refused.is_none()); // checks workspace_wait_read_rule with retry_review::check_workspace_wait_read_rule in retry_review::workspace_wait_read_rule
}
pub fn check_detail_flags_rule(not_applicable: bool, suppressed: bool) {
    let flags = detail_flags(not_applicable, suppressed);
    assert(flags.1 == suppressed);
    let retained = detail_flags(false, false);
    assert(retained == (true, false));
    let suppressed = detail_flags(false, true);
    assert(suppressed == (false, true)); // checks detail_flags_rule with retry_review::check_detail_flags_rule in retry_review::detail_flags_rule
}
pub fn check_store_detail_rule(discovery: bool, text: &str) {
    let result = store_detail(discovery, text);
    assert(result is DiscoveryDeadline ==> discovery && text@ == "discovery deadline"@);
    let retained = store_detail(true, "discovery deadline");
    assert(retained is DiscoveryDeadline);
    let suppressed = store_detail(false, "discovery deadline");
    assert(suppressed is Suppressed); // checks store_detail_rule with retry_review::check_store_detail_rule in retry_review::store_detail_rule
}
pub fn check_ownership_detail_rule(acquire: bool, handoff: bool, text: &str) {
    let result = ownership_detail(acquire, handoff, text);
    assert(result is ReceiverRevocationUnconfirmed ==> handoff && text@ == "receiving runtime revocation failed"@);
    let retained = ownership_detail(false, true, "receiving runtime revocation failed");
    assert(retained is ReceiverRevocationUnconfirmed);
    let suppressed = ownership_detail(true, false, "receiving runtime revocation failed");
    assert(suppressed is Suppressed); // checks ownership_detail_rule with retry_review::check_ownership_detail_rule in retry_review::ownership_detail_rule
}
pub fn check_hold_sample_reason_rule(reason: &str) {
    let result = hold_sample_reason(reason);
    assert(result == Some(HoldSampleReason::Conflict) ==> reason@ == "conflict"@);
    let recognized = hold_sample_reason("raced");
    assert(recognized == Some(HoldSampleReason::Raced)); // checks hold_sample_reason_rule with retry_review::check_hold_sample_reason_rule in retry_review::hold_sample_reason_rule
    let unknown = hold_sample_reason("arbitrary detail");
    assert(unknown.is_none());
}
pub fn check_agent_maintenance_rule(stopping: bool, deleting: bool) {
    let result = agent_maintenance(stopping, deleting);
    assert(!result ==> !stopping && !deleting);
    let admitted = agent_maintenance(false, true);
    assert(admitted); // checks agent_maintenance_rule with retry_review::check_agent_maintenance_rule in retry_review::agent_maintenance_rule
    let refused = agent_maintenance(false, false);
    assert(!refused);
}
pub fn check_sandbox_interactive_rule(provisioning: bool, reviving: bool) {
    let result = sandbox_interactive(provisioning, reviving);
    assert(result ==> provisioning || reviving);
    let admitted = sandbox_interactive(false, true);
    assert(admitted); // checks sandbox_interactive_rule with retry_review::check_sandbox_interactive_rule in retry_review::sandbox_interactive_rule
    let refused = sandbox_interactive(false, false);
    assert(!refused);
}
pub fn check_schedule_outcome_rule(outcome: Option<ScheduleOutcome>) {
    let result = schedule_outcome(outcome, false);
    assert(result@ != "pacing_hold"@);
    let found = schedule_outcome(Some(ScheduleOutcome::Idle), true);
    assert(found@ == "pacing_hold"@); // checks schedule_outcome_rule with retry_review::check_schedule_outcome_rule in retry_review::schedule_outcome_rule
    let error = schedule_outcome(None, true);
    assert(error@ == "error"@);
}
pub fn check_store_outcome_rule(success: bool, unavailable: bool, corrupt: bool, conflict: bool) {
    let result = store_outcome(success, unavailable, corrupt, conflict);
    assert(result is Complete ==> success);
    let conflict = store_outcome(false, false, false, true);
    assert(conflict is Conflict); // checks store_outcome_rule with retry_review::check_store_outcome_rule in retry_review::store_outcome_rule
    let refused = store_outcome(false, false, false, false);
    assert(refused is Refused);
}
pub fn check_loss_label_rule(kind: LossKind) {
    let result = loss_label(kind);
    assert(result@ == "error"@ ==> kind is Error);
    let superseded = loss_label(LossKind::Superseded);
    assert(superseded@ == "superseded"@); // checks loss_label_rule with retry_review::check_loss_label_rule in retry_review::loss_label_rule
    let error = loss_label(LossKind::Error);
    assert(error@ == "error"@);
}
pub fn check_hold_contribution_rule(refers: bool, owned: bool, eligible: bool) {
    let result = hold_contribution(refers, owned, eligible);
    assert(result is Matching ==> refers && owned && eligible);
    let own = hold_contribution(true, true, true);
    assert(own is Matching);
    let foreign = hold_contribution(true, false, true);
    assert(foreign is Reject); // checks hold_contribution_rule with retry_review::check_hold_contribution_rule in retry_review::hold_contribution_rule
}
pub fn check_terminated_diagnostic_rule(panic: bool) {
    let result = terminated_diagnostic(panic);
    assert(result.0 == panic);
    let panic = terminated_diagnostic(true);
    assert(panic == (true, true)); // checks terminated_diagnostic_rule with retry_review::check_terminated_diagnostic_rule in retry_review::terminated_diagnostic_rule
    let cancelled = terminated_diagnostic(false);
    assert(cancelled == (false, false));
}
pub fn check_retry_duration_parts_rule(nanos: u128) {
    let parts = retry_duration_parts(nanos);
    assert(parts.1 < 1_000_000_000 && (nanos < 1_000_000_000 ==> parts.0 == 0 && parts.1 as int == nanos as int)); // checks retry_duration_parts_rule with retry_review::check_retry_duration_parts_rule in retry_review::retry_duration_keeps_seconds_and_subseconds
    let seconds_and_fraction = retry_duration_parts(2_000_000_003);
    assert(seconds_and_fraction == (2, 3));
    let first_wrapped_second = retry_duration_parts((u64::MAX as u128 + 1) * 1_000_000_000);
    assert(first_wrapped_second == (0, 0));
}

}

use cma_sandbox_ops::lifecycle_failure::{
    claim_failure_fields, lifecycle_detail_flags, ownership_failure_fields,
    store_failure_fields, unavailable_detail, CauseClass, ClaimFailureSource, DetailCode,
    Origin, OwnershipFailureSource, StoreFailureSource,
};

verus! {
pub fn check_lifecycle_detail_flags_rule() {
    let hidden = lifecycle_detail_flags(DetailCode::Suppressed);
    assert(hidden == (false, true)); // checks lifecycle_detail_flags_rule with retry_review::check_lifecycle_detail_flags_rule in retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    let kept = lifecycle_detail_flags(DetailCode::StartupDeadline);
    assert(kept == (true, false));
    let absent = lifecycle_detail_flags(DetailCode::NotApplicable);
    assert(absent == (false, false));
}

pub fn check_unavailable_detail_rule() {
    let deadline = unavailable_detail(UnavailableDetail::StartupDeadline);
    assert(deadline == DetailCode::StartupDeadline); // checks unavailable_detail_rule with retry_review::check_unavailable_detail_rule in retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    let hidden = unavailable_detail(UnavailableDetail::Suppressed);
    assert(hidden == DetailCode::Suppressed);
}

pub fn check_store_failure_fields_rule() {
    let conflict = store_failure_fields(Origin::Reconciliation, StoreFailureSource::Conflict);
    assert(conflict == (CauseClass::StoreConflict, DetailCode::NotApplicable)); // checks store_failure_fields_rule with retry_review::check_store_failure_fields_rule in retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    let bad = store_failure_fields(Origin::Discovery, StoreFailureSource::Corrupt);
    assert(bad == (CauseClass::StoredDataInvalid, DetailCode::Suppressed));
    let found = store_failure_fields(Origin::Discovery, StoreFailureSource::Unavailable("discovery deadline"));
    assert(found == (CauseClass::StoreUnavailable, DetailCode::DiscoveryDeadline));
    let hidden = store_failure_fields(Origin::Claim, StoreFailureSource::Unavailable("discovery deadline"));
    assert(hidden == (CauseClass::StoreUnavailable, DetailCode::Suppressed));
}

pub fn check_claim_failure_fields_rule() {
    let already_seen = claim_failure_fields(
        StoreFailureSource::Unavailable("source"),
        Some(ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision: 7 }),
        Some(5),
    );
    assert(already_seen.2.is_none()); // checks claim_failure_fields_rule with retry_review::check_claim_failure_fields_rule in retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    let first = claim_failure_fields(
        StoreFailureSource::Unavailable("source"),
        Some(ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision: 7 }),
        None,
    );
    assert(first == (CauseClass::StoreUnavailable, DetailCode::WorkspaceWaitParentFenceExhausted, Some(7)));
    let wrong_source = claim_failure_fields(
        StoreFailureSource::Conflict,
        Some(ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision: 7 }),
        None,
    );
    assert(wrong_source == (CauseClass::StoreConflict, DetailCode::NotApplicable, None));
}

pub fn check_ownership_failure_fields_rule() {
    let invalid = ownership_failure_fields(Origin::OwnershipAcquire, OwnershipFailureSource::Invalid);
    assert(invalid == (CauseClass::OwnershipInvalid, DetailCode::Suppressed)); // checks ownership_failure_fields_rule with retry_review::check_ownership_failure_fields_rule in retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    let handoff = ownership_failure_fields(
        Origin::Handoff, OwnershipFailureSource::Unavailable("receiving runtime revocation failed"),
    );
    assert(handoff == (CauseClass::OwnershipUnavailable, DetailCode::ReceiverRevocationUnconfirmed));
    let acquire = ownership_failure_fields(
        Origin::OwnershipAcquire, OwnershipFailureSource::Unavailable("receiving runtime revocation failed"),
    );
    assert(acquire == (CauseClass::OwnershipUnavailable, DetailCode::Suppressed));
}
}
