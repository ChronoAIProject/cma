use cma_sandbox_ops::retry_rules::LossKind;
use cma_sandbox_ops::sandbox::reconciliation_loss_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retain_lost_binding_rule() {
    let retained = retain_lost_binding(true, Some(b"agent-sandbox:"));
    assert(retained); // checks retain_lost_binding_rule with reconciliation_loss_client::check_retain_lost_binding_rule in reconciliation_loss::loss_checks_placement_before_writing_the_original_observation
    let short = retain_lost_binding(true, Some(b"agent-sandbox"));
    assert(!short);
    let no_home = retain_lost_binding(false, Some(b"agent-sandbox:"));
    assert(!no_home);
    let absent = retain_lost_binding(true, None);
    assert(!absent);
}

pub fn check_registered_loss_publisher_rule() {
    let registered = registered_loss_publisher(Some((19u64, true)));
    assert(registered == Some(19)); // checks registered_loss_publisher_rule with reconciliation_loss_client::check_registered_loss_publisher_rule in reconciliation_loss::loss_checks_placement_before_writing_the_original_observation
    let unregistered = registered_loss_publisher(Some((19u64, false)));
    assert(unregistered.is_none());
    let absent = registered_loss_publisher::<u64>(None);
    assert(absent.is_none());
}

pub fn check_handled_loss_rule() {
    let failed = handled_loss(LossKind::Failed);
    assert(failed); // checks handled_loss_rule with reconciliation_loss_client::check_handled_loss_rule in reconciliation_loss::loss_checks_placement_before_writing_the_original_observation
    let scheduled = handled_loss(LossKind::RecoveryScheduled);
    assert(scheduled);
    let superseded = handled_loss(LossKind::Superseded);
    assert(!superseded);
    let not_eligible = handled_loss(LossKind::NotEligible);
    assert(!not_eligible);
    let error = handled_loss(LossKind::Error);
    assert(!error);
}

pub fn check_startup_loss_page_rule() {
    let new_revision = startup_loss_page(true, Some(17), 19);
    assert(new_revision); // checks startup_loss_page_rule with reconciliation_loss_client::check_startup_loss_page_rule in reconciliation_loss::startup_page_preserves_cursor_and_records_only_final_settlement
    let first = startup_loss_page(true, None, 19);
    assert(first);
    let same = startup_loss_page(true, Some(19), 19);
    assert(!same);
    let unregistered = startup_loss_page(false, Some(17), 19);
    assert(!unregistered);
}

pub fn check_completed_loss_revision_rule() {
    let final_page = completed_loss_revision(19, &StartupPage::<u64>::Settled { next: None });
    assert(final_page == Some(19)); // checks completed_loss_revision_rule with reconciliation_loss_client::check_completed_loss_revision_rule in reconciliation_loss::startup_page_preserves_cursor_and_records_only_final_settlement
    let next_page = completed_loss_revision(19, &StartupPage::Settled { next: Some(20u64) });
    assert(next_page.is_none());
    let retry = completed_loss_revision(19, &StartupPage::<u64>::Retry);
    assert(retry.is_none());
    let lost = completed_loss_revision(19, &StartupPage::<u64>::AuthorityLost);
    assert(lost.is_none());
}

}
