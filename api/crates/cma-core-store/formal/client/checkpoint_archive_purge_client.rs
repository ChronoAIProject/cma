use cma_core_store::checkpoint_objects::{model_rules::*, purge_rules::*};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use vstd::prelude::*;

verus! {
    fn held() {
        let pending = checkpoint_archive_held(Some(true));
        let verified = checkpoint_archive_held(Some(false));
        let missing = checkpoint_archive_held(None);
        assert(pending && !verified && !missing); // checks checkpoint_archive_held_rule with checkpoint_archive_purge_client::held in checkpoint_archive_purge::only_an_unfinished_retirement_archive_holds
    }

    fn start(id: &str) {
        let abandoned = checkpoint_cleanup_start(None, CHECKPOINT_ARCHIVE_UPLOADING, id);
        let deleting = checkpoint_cleanup_start(Some(false), CHECKPOINT_ARCHIVE_DELETING, id);
        let published = checkpoint_cleanup_start(None, CHECKPOINT_ARCHIVE_PUBLISHED, id);
        let held = checkpoint_cleanup_start(Some(true), CHECKPOINT_ARCHIVE_DELETING, id);
        assert(deleting is Some && held is None);
        assert((abandoned matches Some(claim) && claim.id@ == id@ && claim.from@[0]@ == "uploading"@ && claim.from@[1]@ == "deleting"@ && claim.to@ == "deleting"@) && published is None); // checks checkpoint_cleanup_start_rule with checkpoint_archive_purge_client::start in checkpoint_archive_purge::a_cleanup_never_claims_a_published_or_held_archive
    }

    fn retirement(id: &str, other: &str)
        requires
            other@ != id@,
    {
        let settled = RetiredSandbox { archive_pending: false, id, status: SandboxStatus::Retired, runtime: false, provision: false, operation: None, capture: false };
        let own = checkpoint_retirement_allowed(settled, id);
        let open = RetiredSandbox { archive_pending: false, id, status: SandboxStatus::Retired, runtime: false, provision: false, operation: None, capture: true };
        let capture = checkpoint_retirement_allowed(open, id);
        let foreign = RetiredSandbox { archive_pending: false, id: other, status: SandboxStatus::Retired, runtime: false, provision: false, operation: None, capture: false };
        let wrong = checkpoint_retirement_allowed(foreign, id);
        let living = RetiredSandbox { archive_pending: false, id, status: SandboxStatus::Retiring, runtime: false, provision: false, operation: None, capture: false };
        let early = checkpoint_retirement_allowed(living, id);
        let retiring = RetiredSandbox { archive_pending: false, id, status: SandboxStatus::Retired, runtime: false, provision: false, operation: Some(MajorOpKind::RetireSandbox), capture: false };
        let last = checkpoint_retirement_allowed(retiring, id);
        let revived = RetiredSandbox { archive_pending: false, id, status: SandboxStatus::Retired, runtime: false, provision: false, operation: Some(MajorOpKind::ReviveSandbox), capture: false };
        let other_work = checkpoint_retirement_allowed(revived, id);
        assert(!early && last && !other_work);
        assert(own && !capture && !wrong); // checks checkpoint_retirement_allowed_rule with checkpoint_archive_purge_client::retirement in checkpoint_archive_purge::each_kind_of_open_work_keeps_the_archives
    }

    fn end() {
        let confirmed = checkpoint_cleanup_end(false, true, false);
        let permanent = checkpoint_cleanup_end(false, false, true);
        assert(confirmed is Remove && permanent is Remove);
        let snapshot = checkpoint_cleanup_end(true, true, true);
        let uncertain = checkpoint_cleanup_end(false, false, false);
        assert(snapshot is Fence && uncertain is Fence); // checks checkpoint_cleanup_end_rule with checkpoint_archive_purge_client::end in checkpoint_archive_purge::a_key_that_can_be_written_again_keeps_its_fence
    }

    fn settles() {
        let both = checkpoint_fence_settles(true, true);
        let planned = checkpoint_fence_settles(true, false);
        let lost = checkpoint_fence_settles(false, true);
        assert(both && !planned && !lost); // checks checkpoint_fence_settles_rule with checkpoint_archive_purge_client::settles in checkpoint_archive_purge::only_a_final_deletion_settles_a_kept_fence
    }

    fn change() {
        let change = checkpoint_sandbox_retirement();
        assert(change.receipt@ == "shared_receipt"@ && change.published@ == "published"@ && change.uploading@ == "uploading"@ && change.to@ == "deleting"@); // checks checkpoint_sandbox_retirement_rule with checkpoint_archive_purge_client::change in checkpoint_archive_purge::retirement_and_cleanup_name_exact_states
    }

    fn page() {
        let page = checkpoint_archive_page();
        assert(page.order@[0].0@ == "cleanup_after"@ && page.order@[0].1 == 1 && page.order@[1].0@ == "_id"@ && page.order@[1].1 == 1 && page.limit == 64); // checks checkpoint_archive_page_rule with checkpoint_archive_purge_client::page in checkpoint_archive_purge::retirement_and_cleanup_name_exact_states
    }

    fn due(now: i64) {
        let due = due_checkpoint_cleanup(now);
        assert(due.states@[0]@ == "uploading"@ && due.states@[1]@ == "deleting"@ && due.comparison@ == "$lte"@ && due.through == now); // checks due_checkpoint_cleanup_rule with checkpoint_archive_purge_client::due in checkpoint_archive_purge::retirement_and_cleanup_name_exact_states
    }

    fn owner(sandbox: &str, other: &str)
        requires
            other@ != sandbox@,
    {
        let own = checkpoint_purge_owner_matches(sandbox, sandbox);
        let foreign = checkpoint_purge_owner_matches(other, sandbox);
        assert(own && !foreign); // checks checkpoint_purge_owner_rule with checkpoint_archive_purge_client::owner in checkpoint_archive_purge::a_purge_refuses_the_archive_of_another_sandbox
    }

    fn complete() {
        let empty = checkpoint_purge_complete(false);
        let left = checkpoint_purge_complete(true);
        assert(empty && !left); // checks checkpoint_purge_complete_rule with checkpoint_archive_purge_client::complete in checkpoint_archive_purge::a_purge_ends_when_no_archive_is_left
    }
}
