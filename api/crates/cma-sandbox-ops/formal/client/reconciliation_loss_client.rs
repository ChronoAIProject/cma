use cma_sandbox_ops::retry_rules::LossKind;
use cma_sandbox_ops::sandbox::reconciliation_loss_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_page_progress_rule() {
    let partial = startup_page_progress(true, None::<u64>, 4, 2, 0, Some(51u64));
    assert(partial == StartupPageProgress::ContinueAt(1)); // checks startup_page_progress_rule with reconciliation_loss_client::check_startup_page_progress_rule in reconciliation_loss::startup_page_uses_only_the_contiguous_settled_prefix
    let lost = startup_page_progress(false, Some(9u64), 4, 2, 0, Some(51u64));
    assert(lost == StartupPageProgress::AuthorityLost);
    let error = startup_page_progress(true, Some(9u64), 4, 0, 1, Some(51u64));
    assert(error == StartupPageProgress::Error(9));
    let retry = startup_page_progress(true, None::<u64>, 4, 2, 1, Some(51u64));
    assert(retry == StartupPageProgress::Retry);
    let complete = startup_page_progress(true, None::<u64>, 4, 4, 0, Some(51u64));
    assert(complete == StartupPageProgress::Finished(Some(51)));
}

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


pub fn check_binding_page_action_rule(cursor: u64) {
    use cma_sandbox_ops::rules::Phase;

    let continuation = binding_page_action(StartupPage::Settled { next: Some(cursor) }, 2, Some(7));
    let leader = binding_page_action::<u64>(StartupPage::Settled { next: None }, 2, Some(7));
    let follower = binding_page_action::<u64>(StartupPage::Settled { next: None }, 2, None);
    let next = binding_page_action::<u64>(StartupPage::Retry, 1, Some(7));
    let final_attempt = binding_page_action::<u64>(StartupPage::Retry, 2, Some(7));
    let overflow = binding_page_action::<u64>(StartupPage::Retry, u8::MAX, Some(7));
    let lost = binding_page_action::<u64>(StartupPage::AuthorityLost, 2, Some(7));
    assert(continuation == (BindingPageAction::Settled { next: Some(cursor), phase: None }) && leader == (BindingPageAction::Settled { next: None, phase: Some(Phase::OrphanInventory) }) && follower == (BindingPageAction::Settled { next: None, phase: Some(Phase::PlatformSpend) }) && next == (BindingPageAction::Retry { attempts: 2 }) && final_attempt == (BindingPageAction::Exhausted { attempts: 3, phase: Phase::PlatformSpend }) && overflow == (BindingPageAction::Exhausted { attempts: u8::MAX, phase: Phase::PlatformSpend }) && lost == BindingPageAction::AuthorityLost); // checks binding_page_action_rule with reconciliation_loss_client::check_binding_page_action_rule in reconciliation_loss::binding_page_updates_keep_exact_cursor_and_retry_limit
}


pub fn check_reconciliation_placement_rule() {
    let buckets = [2u16, 9];
    assert(buckets@ =~= seq![2u16, 9u16]);
    assert(buckets@[1] == 9);
    assert forall|index: int| 0 <= index < buckets@.len() implies #[trigger] buckets@[index] != 3 by {
        assert(index == 0 || index == 1);
    }
    let current = reconciliation_placement_matches(7, Some((7, &buckets)), 9);
    let stale = reconciliation_placement_matches(7, Some((8, &buckets)), 9);
    let foreign = reconciliation_placement_matches(7, Some((7, &buckets)), 3);
    let absent = reconciliation_placement_matches(7, None, 9);
    assert(current && !stale && !foreign && !absent); // checks reconciliation_placement_rule with reconciliation_loss_client::check_reconciliation_placement_rule in reconciliation_loss::reconciliation_keeps_exact_placement_and_orphan_authority
}

pub fn check_reconciliation_rank_zero_rule(view: u64) {
    let leader = reconciliation_rank_zero(7, Some((view, 7, true)));
    let follower = reconciliation_rank_zero(7, Some((view, 7, false)));
    let stale = reconciliation_rank_zero(7, Some((view, 8, true)));
    let absent = reconciliation_rank_zero::<u64>(7, None);
    assert(leader == Some(view) && follower == None && stale == None && absent == None); // checks reconciliation_rank_zero_rule with reconciliation_loss_client::check_reconciliation_rank_zero_rule in reconciliation_loss::reconciliation_keeps_exact_placement_and_orphan_authority
}

pub fn check_reconciliation_orphan_fence_rule() {
    let exact = reconciliation_orphan_fence(7, 21, 7, Some(21));
    let stale = reconciliation_orphan_fence(7, 21, 8, Some(21));
    let changed = reconciliation_orphan_fence(7, 21, 7, Some(22));
    let absent = reconciliation_orphan_fence(7, 21, 7, None);
    assert(exact && !stale && !changed && !absent); // checks reconciliation_orphan_fence_rule with reconciliation_loss_client::check_reconciliation_orphan_fence_rule in reconciliation_loss::reconciliation_keeps_exact_placement_and_orphan_authority
}

pub fn check_reconciliation_orphan_member_rule() {
    let exact = reconciliation_orphan_member("owner", Some("owner"));
    let replaced = reconciliation_orphan_member("owner", Some("successor"));
    let none = reconciliation_orphan_member("owner", None);
    assert(exact && !replaced && !none); // checks reconciliation_orphan_member_rule with reconciliation_loss_client::check_reconciliation_orphan_member_rule in reconciliation_loss::reconciliation_keeps_exact_placement_and_orphan_authority
}

pub fn check_reconciliation_unscoped_orphan_rule() {
    let fixture = reconciliation_unscoped_orphan(true, 0);
    let production = reconciliation_unscoped_orphan(false, 0);
    let fenced = reconciliation_unscoped_orphan(true, 1);
    assert(fixture && !production && !fenced); // checks reconciliation_unscoped_orphan_rule with reconciliation_loss_client::check_reconciliation_unscoped_orphan_rule in reconciliation_loss::reconciliation_keeps_exact_placement_and_orphan_authority
}

pub fn check_reconciliation_confirmation_rule() {
    let granted = reconciliation_confirmation(true, "conflict");
    let refused = reconciliation_confirmation(false, "conflict");
    assert(granted == Ok(()) && refused == Err("conflict")); // checks reconciliation_confirmation_rule with reconciliation_loss_client::check_reconciliation_confirmation_rule in reconciliation_loss::orphan_confirmation_rereads_leader_only_after_success
}

pub fn check_reconciliation_entry_rule() {
    let production = reconciliation_entry(false, false, None, Some(None));
    let routed_fixture = reconciliation_entry(true, true, None, Some(None));
    let unscoped_fixture = reconciliation_entry(true, false, None, Some(None));
    let exact = reconciliation_entry(false, true, Some(7), Some(Some(7)));
    let stale = reconciliation_entry(false, true, Some(7), Some(Some(8)));
    let unscoped_progress = reconciliation_entry(false, true, Some(7), Some(None));
    let first = reconciliation_entry(false, true, Some(7), None);
    assert(production == ReconciliationEntry::Refused && routed_fixture == ReconciliationEntry::Refused && unscoped_fixture == ReconciliationEntry::Reuse && exact == ReconciliationEntry::Reuse && stale == ReconciliationEntry::Reset && unscoped_progress == ReconciliationEntry::Reset && first == ReconciliationEntry::Reuse); // checks reconciliation_entry_rule with reconciliation_loss_client::check_reconciliation_entry_rule in reconciliation_loss::reconciliation_entry_requires_current_placement
}

pub fn check_reconciliation_step_deadline_rule() {
    use cma_sandbox_ops::rules::Phase;

    let scoped_authority = reconciliation_step_deadline(true, Phase::Authority);
    let ordinary_authority = reconciliation_step_deadline(false, Phase::Authority);
    let scoped_cleanup = reconciliation_step_deadline(true, Phase::OrphanAuthority);
    assert(!scoped_authority && ordinary_authority && scoped_cleanup); // checks reconciliation_step_deadline_rule with reconciliation_loss_client::check_reconciliation_step_deadline_rule in reconciliation_loss::only_scoped_authority_drains_without_a_step_deadline
}

pub fn check_orphan_scan_entry_rule() {
    use cma_sandbox_ops::rules::Phase;

    let ordinary = orphan_scan_entry(Phase::Authority, true, true, None);
    let unscoped = orphan_scan_entry(Phase::Runtimes, false, false, None);
    let missing = orphan_scan_entry(Phase::Runtimes, false, true, None);
    let disabled = orphan_scan_entry(Phase::Runtimes, true, true, Some(7));
    let admitted = orphan_scan_entry(Phase::Runtimes, false, true, Some(7));
    assert(ordinary == OrphanScanEntry::RunPhase && unscoped == OrphanScanEntry::RunPhase && missing == OrphanScanEntry::Withdraw && disabled == OrphanScanEntry::Withdraw && admitted == OrphanScanEntry::ConfirmClaim); // checks orphan_scan_entry_rule with reconciliation_loss_client::check_orphan_scan_entry_rule in reconciliation_loss::orphan_inventory_route_and_reset_stay_in_orphan_phases
}

pub fn check_orphan_inventory_reset_rule() {
    use cma_sandbox_ops::rules::Phase;

    let absent = orphan_inventory_reset(Phase::Authority, true);
    let admitted = orphan_inventory_reset(Phase::Runtimes, true);
    let withdrawn = orphan_inventory_reset(Phase::Runtimes, false);
    assert(absent == None && admitted == Some(Phase::OrphanInventory) && withdrawn == Some(Phase::PlatformSpend)); // checks orphan_inventory_reset_rule with reconciliation_loss_client::check_orphan_inventory_reset_rule in reconciliation_loss::orphan_inventory_route_and_reset_stay_in_orphan_phases
}

pub fn check_orphan_home_lease_rule() {
    let selected = orphan_home_lease(Some(("local-member", 7)), Some(17));
    let missing = orphan_home_lease(Some(("local-member", 7)), None);
    let fixture = orphan_home_lease(None, Some(19));
    assert(selected is Ok);
    assert(selected.unwrap().member@ == "local-member"@);
    assert(selected.unwrap().revision == 7);
    assert(selected.unwrap().fence == 17);
    assert(missing is Err);
    assert(fixture is Ok);
    assert(fixture.unwrap().member@ == "fixture-member"@);
    assert(fixture.unwrap().revision == 0);
    assert(fixture.unwrap().fence == 0); // checks orphan_home_lease_rule with reconciliation_loss_client::check_orphan_home_lease_rule in reconciliation_loss::orphan_home_lease_keeps_original_custody
}

pub fn check_orphan_custody_page_end_rule(cursor: u64) {
    use cma_sandbox_ops::rules::Phase;

    let partial = orphan_custody_page_end(&Some(cursor));
    let complete = orphan_custody_page_end(&None::<u64>);
    assert(partial == None && complete == Some(Phase::Runtimes)); // checks orphan_custody_page_end_rule with reconciliation_loss_client::check_orphan_custody_page_end_rule in reconciliation_loss::orphan_custody_only_advances_after_the_final_page
}

pub fn check_orphan_custody_read_rule(page: u64, error: u64) {
    let readable = orphan_custody_read::<u64, u64>(Ok(page));
    let corrupt = orphan_custody_read::<u64, u64>(Err(OrphanCustodyFailure::Corrupt));
    let unavailable = orphan_custody_read::<u64, u64>(Err(OrphanCustodyFailure::Other(error)));
    assert(readable == Ok(Some(page)) && corrupt == Ok(None) && unavailable == Err(error)); // checks orphan_custody_read_rule with reconciliation_loss_client::check_orphan_custody_read_rule in reconciliation_loss::custody_read_checks_the_live_claim_only_for_a_readable_page
}

pub fn check_reconciliation_binding_phase_rule() {
    use cma_sandbox_ops::rules::Phase;

    let inventory = reconciliation_binding_phase(Phase::Inventory);
    let binding = reconciliation_binding_phase(Phase::Authority);
    let orphan = reconciliation_binding_phase(Phase::OrphanInventory);
    assert(inventory && binding && !orphan); // checks reconciliation_binding_phase_rule with reconciliation_loss_client::check_reconciliation_binding_phase_rule in reconciliation_loss::binding_refresh_precedes_retained_tail_and_completion
}

pub fn check_reconciliation_queue_refresh_rule() {
    use cma_sandbox_ops::rules::Phase;

    let tail = reconciliation_queue_refresh(false, Phase::Runtimes);
    let binding = reconciliation_queue_refresh(false, Phase::Authority);
    let refreshing = reconciliation_queue_refresh(true, Phase::Runtimes);
    assert(tail && !binding && !refreshing); // checks reconciliation_queue_refresh_rule with reconciliation_loss_client::check_reconciliation_queue_refresh_rule in reconciliation_loss::binding_refresh_precedes_retained_tail_and_completion
}

pub fn check_reconciliation_refresh_finish_rule() {
    use cma_sandbox_ops::rules::Phase;

    let pending = reconciliation_refresh_finish(Some(Phase::Authority), Phase::Complete);
    let resume_tail = reconciliation_refresh_finish(Some(Phase::OrphanInventory), Phase::Runtimes);
    let completed = reconciliation_refresh_finish(Some(Phase::OrphanInventory), Phase::Complete);
    let no_refresh = reconciliation_refresh_finish(None, Phase::Complete);
    assert(!pending.clear_refresh && !pending.complete && resume_tail.clear_refresh && !resume_tail.complete && completed.clear_refresh && completed.complete && !no_refresh.clear_refresh && no_refresh.complete); // checks reconciliation_refresh_finish_rule with reconciliation_loss_client::check_reconciliation_refresh_finish_rule in reconciliation_loss::binding_refresh_precedes_retained_tail_and_completion
}

pub fn check_orphan_fence_change_rule() {
    let untouched = orphan_fence_change(None, None);
    let same = orphan_fence_change(Some(7), Some(7));
    let lost = orphan_fence_change(Some(7), None);
    let replaced = orphan_fence_change(Some(7), Some(21));
    let acquired = orphan_fence_change(None, Some(17));
    assert(untouched == OrphanFenceChange::Unchanged && same == OrphanFenceChange::Unchanged && lost == OrphanFenceChange::Lost && replaced == OrphanFenceChange::Acquired(21) && acquired == OrphanFenceChange::Acquired(17)); // checks orphan_fence_change_rule with reconciliation_loss_client::check_orphan_fence_change_rule in reconciliation_loss::orphan_fence_changes_keep_the_exact_new_token
}

pub fn check_orphan_renewed_fence_rule(fence: u64) {
    let accepted = orphan_renewed_fence(fence, true);
    let lost = orphan_renewed_fence(fence, false);
    assert(accepted == Some(fence) && lost == None); // checks orphan_renewed_fence_rule with reconciliation_loss_client::check_orphan_renewed_fence_rule in reconciliation_loss::orphan_renewal_checks_leader_only_after_a_fence
}

}
