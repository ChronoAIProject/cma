use cma_core_store::retirement_archive::original_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn check_archive_original_bound<'a>(stored: ArchiveBinding<'a>, operation: &'a str)
    requires operation@ != stored.operation@,
{
    let same = archive_original_bound(stored, stored, true);
    let bytes = archive_original_bound(stored, stored, false);
    let other = archive_original_bound(stored, ArchiveBinding { operation, plan: stored.plan, source: stored.source, exclusion: stored.exclusion, sandbox: stored.sandbox }, true);
    assert(same && !bytes && !other); // checks archive_original_bound_rule with check_archive_original_bound in retirement_archive_original::an_archive_belongs_to_one_request
}

fn check_archive_admission_unchanged(digest: &str, other: &str)
    requires digest@ != other@,
{
    let next = archive_admission_unchanged(4, 5, digest, digest);
    let later = archive_admission_unchanged(4, 6, digest, digest);
    let changed = archive_admission_unchanged(4, 5, digest, other);
    let last = archive_admission_unchanged(u64::MAX, 0, digest, digest);
    assert(next && !later && !changed && !last); // checks archive_admission_unchanged_rule with check_archive_admission_unchanged in retirement_archive_original::an_unfinished_archive_keeps_its_admitted_record
}

fn check_archive_fence_held() {
    let held = archive_fence_held(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, Some(true));
    let other = archive_fence_held(MajorOpKind::PauseSandbox, OpExecPhase::Executing, 7, Some(true));
    let rollback = archive_fence_held(MajorOpKind::RetireSandbox, OpExecPhase::FencingRollback, 7, Some(true));
    let unfenced = archive_fence_held(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 0, Some(true));
    let slot = archive_fence_held(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, Some(false));
    let unknown = archive_fence_held(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, None);
    assert(held == Some(7u64) && other is None && rollback is None && unfenced is None && slot is None && unknown is None); // checks archive_fence_held_rule with check_archive_fence_held in retirement_archive_original::only_a_running_retirement_holds_the_fence
}

fn check_archive_source_owned(sandbox: &str, other: &str)
    requires sandbox@ != other@,
{
    let owned = archive_source_owned(Some(sandbox), sandbox, true);
    let moved = archive_source_owned(Some(sandbox), sandbox, false);
    let foreign = archive_source_owned(Some(other), sandbox, true);
    let missing = archive_source_owned(None, sandbox, true);
    assert(owned && !moved && !foreign && !missing); // checks archive_source_owned_rule with check_archive_source_owned in retirement_archive_original::the_source_is_that_of_the_sandbox_and_its_owner
}

fn check_archive_lease_continued(operation: &str, other: &str)
    requires operation@ != other@,
{
    let same = archive_lease_continued(true, (operation, 3), (operation, 3));
    let released = archive_lease_continued(false, (operation, 3), (operation, 3));
    let replaced = archive_lease_continued(true, (operation, 3), (other, 3));
    let fenced = archive_lease_continued(true, (operation, 3), (operation, 4));
    assert(same && !released && !replaced && !fenced); // checks archive_lease_continued_rule with check_archive_lease_continued in retirement_archive_original::a_leased_original_continues_under_its_first_fence
}

fn check_archive_intent_accepted(value: &str, other: &str)
    requires value@ != other@,
{
    let exact = archive_intent_accepted(ArchiveIntent { status: SandboxStatus::Retiring, to: Some(SandboxStatus::Retiring), revisions: (4, 4), homes: (value, value), intents: (value, value), sandboxes: (value, value) });
    let active = archive_intent_accepted(ArchiveIntent { status: SandboxStatus::Active, to: Some(SandboxStatus::Retiring), revisions: (4, 4), homes: (value, value), intents: (value, value), sandboxes: (value, value) });
    let event = archive_intent_accepted(ArchiveIntent { status: SandboxStatus::Retiring, to: None, revisions: (4, 4), homes: (value, value), intents: (value, value), sandboxes: (value, value) });
    let home = archive_intent_accepted(ArchiveIntent { status: SandboxStatus::Retiring, to: Some(SandboxStatus::Retiring), revisions: (4, 4), homes: (other, value), intents: (value, value), sandboxes: (value, value) });
    let sandbox = archive_intent_accepted(ArchiveIntent { status: SandboxStatus::Retiring, to: Some(SandboxStatus::Retiring), revisions: (4, 4), homes: (value, value), intents: (value, value), sandboxes: (other, value) });
    assert(exact && !active && !event && !home && !sandbox); // checks archive_intent_accepted_rule with check_archive_intent_accepted in retirement_archive_original::an_original_without_a_lease_needs_its_exact_event
}

fn check_archive_release_window() {
    let window = archive_release_window(10u64, 20u64);
    assert(window.opened@ == "$lte"@ && window.from == 10 && window.open@ == "$lt"@ && window.until == 20); // checks archive_release_window_rule with check_archive_release_window in retirement_archive_original::a_release_is_open_from_its_first_second_to_before_its_last
}

fn check_archive_release_millis() {
    let second = archive_release_millis(2);
    let last = archive_release_millis(9_223_372_036_854_775);
    let beyond = archive_release_millis(9_223_372_036_854_776);
    assert(second == Some(2_000i64) && last is Some && beyond is None); // checks archive_release_millis_rule with check_archive_release_millis in retirement_archive_original::a_release_time_beyond_the_database_is_refused
}

}
