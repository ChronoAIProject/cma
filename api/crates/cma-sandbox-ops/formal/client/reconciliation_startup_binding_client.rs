use cma_sandbox_domain::{
    lease::{lease_facts, lease_renews_rule, ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::*;
use cma_sandbox_ops::review_rules::StartupFailure;
use vstd::prelude::*;

verus! {
pub fn check_startup_binding_route_rule() {
    let missing = startup_binding_route(SandboxStatus::Rotating, false, Some(MajorOpKind::UpdateSandboxImage));
    assert(missing == BindingRoute::RetireHold); // checks startup_binding_route_rule with reconciliation_startup_binding_client::check_startup_binding_route_rule in reconciliation_loss::startup_binding_route_preserves_page_branches
    let updating = startup_binding_route(SandboxStatus::Rotating, true, Some(MajorOpKind::UpdateSandboxImage));
    assert(updating == BindingRoute::KeepImageHold);
    let other_op = startup_binding_route(SandboxStatus::Rotating, true, Some(MajorOpKind::ReviveSandbox));
    assert(other_op == BindingRoute::Inspect);
    let reviving = startup_binding_route(SandboxStatus::Reviving, false, None);
    assert(reviving == BindingRoute::ResumeRevive);
    let paused = startup_binding_route(SandboxStatus::Paused, false, None);
    assert(paused == BindingRoute::AdmitRevive);
    let terminal = startup_binding_route(SandboxStatus::Retiring, true, None);
    assert(terminal == BindingRoute::RetireHold);
    let attached = startup_binding_route(SandboxStatus::Reviving, true, None);
    assert(attached == BindingRoute::Inspect);
}

pub fn check_startup_inspection_generation_rule() {
    let zero = startup_inspection_generation(Some(0), 0);
    assert(!zero); // checks startup_inspection_generation_rule with reconciliation_startup_binding_client::check_startup_inspection_generation_rule in reconciliation_loss::startup_inspection_requires_the_recorded_positive_generation
    let different = startup_inspection_generation(Some(7), 8);
    assert(!different);
    let missing = startup_inspection_generation(None, 7);
    assert(!missing);
    let matching = startup_inspection_generation(Some(7), 7);
    assert(matching);
}

pub fn check_startup_inspection_matches_rule(expected: &str, observed: &str)
    requires expected@ != observed@,
{
    let foreign = startup_inspection_matches(("sandbox", "runtime", 7, expected), ("sandbox", "runtime", 7, observed), true);
    assert(!foreign); // checks startup_inspection_matches_rule with reconciliation_startup_binding_client::check_startup_inspection_matches_rule in reconciliation_loss::startup_inspection_refuses_a_foreign_image
    let matching = startup_inspection_matches(("sandbox", "runtime", 7, expected), ("sandbox", "runtime", 7, expected), true);
    assert(matching);
    let stopped = startup_inspection_matches(("sandbox", "runtime", 7, expected), ("sandbox", "runtime", 7, expected), false);
    assert(!stopped);
}

pub fn check_startup_observed_lease_matches_rule(recorded: &ActiveOpLease, observed: &ActiveOpLease)
    requires lease_facts(recorded).5 < lease_facts(observed).5,
        lease_renews_rule(recorded, observed, true),
{
    let renewed = startup_observed_lease_matches(Some(recorded), Some(observed));
    assert(!renewed); // checks startup_observed_lease_matches_rule with reconciliation_startup_binding_client::check_startup_observed_lease_matches_rule in reconciliation_loss::startup_replaced_process_requires_the_exact_optional_lease
    let both_absent = startup_observed_lease_matches(None, None);
    assert(both_absent);
    let missing = startup_observed_lease_matches(Some(recorded), None);
    assert(!missing);
    let matching = startup_observed_lease_matches(Some(recorded), Some(recorded));
    assert(matching);
}

pub fn check_startup_publication_effect_rule() {
    let already_observed = startup_publication_effect(Publication::AlreadyObserved);
    assert(already_observed == BindingPublication::Settle); // checks startup_publication_effect_rule with reconciliation_startup_binding_client::check_startup_publication_effect_rule in reconciliation_loss::startup_publication_wakes_only_after_the_confirmed_write
    let published = startup_publication_effect(Publication::Published);
    assert(published == BindingPublication::WakeAndSettle);
    let superseded = startup_publication_effect(Publication::Superseded);
    assert(superseded == BindingPublication::Conflict);
    let stale = startup_publication_effect(Publication::StaleFence);
    assert(stale == BindingPublication::Conflict);
}

pub fn check_startup_inspection_effect_rule() {
    let uncategorized = startup_inspection_effect(BindingInspection::Unavailable, None);
    assert(uncategorized == InspectionEffect::Propagate); // checks startup_inspection_effect_rule with reconciliation_startup_binding_client::check_startup_inspection_effect_rule in reconciliation_loss::startup_inspection_preserves_classified_and_unclassified_errors
    let transient = startup_inspection_effect(BindingInspection::Unavailable, Some(StartupFailure::Unavailable));
    assert(transient == InspectionEffect::Unavailable);
    let refusal = startup_inspection_effect(BindingInspection::Unavailable, Some(StartupFailure::NativeHomeIdentity));
    assert(refusal == InspectionEffect::Refused);
    let raced = startup_inspection_effect(BindingInspection::Conflict, Some(StartupFailure::Unavailable));
    assert(raced == InspectionEffect::Raced);
    let no_status = startup_inspection_effect(BindingInspection::WithoutStatus, None);
    assert(no_status == InspectionEffect::Refused);
    let ready = startup_inspection_effect(BindingInspection::WithStatus, None);
    assert(ready == InspectionEffect::Proceed);
}

pub fn check_startup_native_refusal_rule(original: u64, observed: u64) {
    let present = startup_native_refusal(original, NativeBindingRead::Present(observed));
    assert((present == NativeRefusal::CompareRetainedBinding) == (observed > original)); // checks startup_native_refusal_rule with reconciliation_startup_binding_client::check_startup_native_refusal_rule in reconciliation_loss::startup_native_refusal_uses_the_original_durable_revision
    assert(observed <= original ==> present == NativeRefusal::KeepProviderRefusal);
    let equal = startup_native_refusal(7, NativeBindingRead::Present(7));
    assert(equal == NativeRefusal::KeepProviderRefusal);
    let newer = startup_native_refusal(7, NativeBindingRead::Present(8));
    assert(newer == NativeRefusal::CompareRetainedBinding);
    let quarantined = startup_native_refusal(7, NativeBindingRead::Quarantined);
    assert(quarantined == NativeRefusal::Conflict);
    let missing = startup_native_refusal(7, NativeBindingRead::Missing);
    assert(missing == NativeRefusal::KeepProviderRefusal);
}

pub fn check_startup_conflict_step_rule(current: bool, from_publication: bool) {
    let step = startup_conflict_step(current, from_publication);
    assert(current ==> step == (BindingStep::RevisionConflict { from_publication })); // checks startup_conflict_step_rule with reconciliation_startup_binding_client::check_startup_conflict_step_rule in reconciliation_loss::startup_binding_attempt_uses_original_row_and_fenced_lease
    assert(!current ==> step == BindingStep::AuthorityLost);
    let unpublished = startup_conflict_step(true, false);
    assert(unpublished == (BindingStep::RevisionConflict { from_publication: false }));
    let lost = startup_conflict_step(false, true);
    assert(lost == BindingStep::AuthorityLost);
}

pub fn check_startup_refresh_action_rule(
    from_publication: bool, original_binding: bool, previous: u64, refreshed: u64, attempt: u8,
) {
    let action = startup_refresh_action(from_publication, original_binding, previous, refreshed, attempt);
    assert((action == RefreshAction::Retry) == (original_binding && attempt < 3 && (!from_publication || refreshed > previous))); // checks startup_refresh_action_rule with reconciliation_startup_binding_client::check_startup_refresh_action_rule in reconciliation_loss::startup_refresh_requires_progress_after_publication_conflicts
    assert((action == RefreshAction::RevisionChurn) == (original_binding
        && refreshed > previous && attempt >= 3));
    let no_progress = startup_refresh_action(true, true, 7, 7, 2);
    assert(no_progress == RefreshAction::Raced);
    let qualifying = startup_refresh_action(true, true, 7, 8, 2);
    assert(qualifying == RefreshAction::Retry);
    let last = startup_refresh_action(true, true, 7, 8, 3);
    assert(last == RefreshAction::RevisionChurn);
    let foreign = startup_refresh_action(true, false, 7, 8, 2);
    assert(foreign == RefreshAction::Raced);
    let lease_race = startup_refresh_action(false, true, 7, 7, 2);
    assert(lease_race == RefreshAction::Retry);
}


pub fn check_startup_refresh_identity_rule(expected: &str, observed: &str)
    requires expected@ != observed@,
{
    let matches = startup_refresh_identity_matches(expected, observed);
    assert(!matches); // checks startup_refresh_identity_rule with reconciliation_startup_binding_client::check_startup_refresh_identity_rule in reconciliation_loss::startup_refresh_requires_progress_after_publication_conflicts
    let exact = startup_refresh_identity_matches(expected, expected);
    assert(exact);
}

pub fn check_startup_status_ready_rule() {
    let without_credential = startup_status_ready(SandboxStatus::Active, true, false);
    assert(!without_credential); // checks startup_status_ready_rule with reconciliation_startup_binding_client::check_startup_status_ready_rule in reconciliation_loss::startup_publication_preserves_readiness_and_the_original_boot
    let without_installation = startup_status_ready(SandboxStatus::Pausing, false, true);
    assert(!without_installation);
    let both = startup_status_ready(SandboxStatus::Active, true, true);
    assert(both);
    let reviving = startup_status_ready(SandboxStatus::Reviving, false, false);
    assert(reviving);
}

pub fn check_startup_boot_publication_rule() {
    let already_known = startup_boot_publication(Some("existing"));
    assert(already_known == Publication::AlreadyObserved); // checks startup_boot_publication_rule with reconciliation_startup_binding_client::check_startup_boot_publication_rule in reconciliation_loss::startup_publication_preserves_readiness_and_the_original_boot
    let first = startup_boot_publication(None);
    assert(first == Publication::Published);
}
}
