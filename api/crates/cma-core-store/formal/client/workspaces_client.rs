use cma_core_store::workspaces::rules::*;
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {
    pub fn only_a_discarded_failure_releases_the_name(class: &str, discarded: &str, removed_at: &str, work: &str) {
        let any = name_release(None, WorkspaceStatus::Failed, Some(class), discarded, work);
        let removed = name_release(Some(removed_at), WorkspaceStatus::Failed, Some(discarded), discarded, work);
        let ready = name_release(None, WorkspaceStatus::Ready, Some(discarded), discarded, work);
        let unnamed = name_release(None, WorkspaceStatus::Failed, None, discarded, work);
        assert((class@ == discarded@ ==> any == Some(work)) && (class@ != discarded@ ==> any is None) && removed == Some(removed_at) && ready is None && unnamed is None); // checks name_release_rule as workspace-row-release with workspaces_client::only_a_discarded_failure_releases_the_name in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn each_origin_keeps_its_stored_name() {
        let manual = origin_name(OriginKind::Manual);
        let profile = origin_name(OriginKind::Profile);
        let trigger = origin_name(OriginKind::Trigger);
        let lifecycle = origin_name(OriginKind::Lifecycle);
        assert(manual@ == "manual"@ && profile@ == "sandbox_profile"@ && trigger@ == "trigger"@ && lifecycle@ == "lifecycle"@); // checks origin_name_rule as workspace-row-origin with workspaces_client::each_origin_keeps_its_stored_name in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn one_foreign_text_refuses_the_row(value: WorkspaceTexts<&str>, other: &str) {
        let stored = WorkspaceTexts { id: Some(value.id), sandbox: Some(value.sandbox), owner: Some(value.owner), name: Some(value.name), origin: Some(value.origin), status: Some(value.status), ready_at: Some(value.ready_at) };
        let same = workspace_texts_agree(stored, value);
        let moved = workspace_texts_agree(WorkspaceTexts { sandbox: Some(other), ..stored }, value);
        let missing = workspace_texts_agree(WorkspaceTexts { ready_at: None, ..stored }, value);
        assert(same && (moved <==> other@ == value.sandbox@) && !missing); // checks workspace_texts_rule as workspace-row-texts with workspaces_client::one_foreign_text_refuses_the_row in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn a_missing_optional_text_needs_an_older_column(stored: &str, value: &str) {
        let any = optional_text_agrees(StoredColumn::Value(stored), Some(value), false);
        let cleared = optional_text_agrees(StoredColumn::Null, None, false);
        let older = optional_text_agrees(StoredColumn::Absent, None, true);
        let missing = optional_text_agrees(StoredColumn::Absent, None, false);
        let lost = optional_text_agrees(StoredColumn::Absent, Some(value), true);
        let foreign = optional_text_agrees(StoredColumn::Other, None, true);
        assert((any <==> stored@ == value@) && cleared && older && !missing && !lost && !foreign); // checks optional_text_rule as workspace-row-optional with workspaces_client::a_missing_optional_text_needs_an_older_column in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn an_index_belongs_to_a_profile_origin(stored: i64) {
        let third = origin_index_agrees(StoredColumn::Value(stored), Some(3));
        let none = origin_index_agrees(StoredColumn::Null, None);
        let left = origin_index_agrees(StoredColumn::Value(stored), None);
        let missing = origin_index_agrees(StoredColumn::Absent, None);
        assert((third <==> stored == 3) && none && !left && !missing); // checks origin_index_rule as workspace-row-index with workspaces_client::an_index_belongs_to_a_profile_origin in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn a_present_shard_must_match(stored: i64, shard: u16) {
        let any = workspace_shard_agrees(StoredColumn::Value(stored), shard);
        let older = workspace_shard_agrees(StoredColumn::Absent, shard);
        let cleared = workspace_shard_agrees(StoredColumn::Null, shard);
        let foreign = workspace_shard_agrees(StoredColumn::Other, shard);
        assert((any <==> stored == shard) && older && !cleared && !foreign); // checks workspace_shard_rule as workspace-row-shard with workspaces_client::a_present_shard_must_match in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn a_stale_counter_refuses_the_row(value: WorkspaceCounters<i64, bool>, other: i64) {
        let stored = WorkspaceCounters { next_worktree: Some(value.next_worktree), revision: Some(value.revision), pending: Some(value.pending) };
        let same = workspace_counters_agree(stored, value);
        let stale = workspace_counters_agree(WorkspaceCounters { revision: Some(other), ..stored }, value);
        let settled = workspace_counters_agree(WorkspaceCounters { pending: Some(!value.pending), ..stored }, value);
        let missing = workspace_counters_agree(WorkspaceCounters { next_worktree: None, ..stored }, value);
        assert(same && (stale <==> other == value.revision) && !settled && !missing); // checks workspace_counters_rule as workspace-row-counters with workspaces_client::a_stale_counter_refuses_the_row in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn the_first_ready_is_written_with_its_event(save: WorkspaceSave<'_>, at: &str, commit: &str, other: &str, authority: bool) {
        let first = WorkspaceSave { expected: 4, stored_revision: 4, revision: 5, execution_kept: true, stored_status: WorkspaceStatus::Preparing, status: WorkspaceStatus::Ready, stored_owner: save.owner, owner: save.owner, stored_sandbox: save.sandbox, sandbox: save.sandbox, ready_at: Some(at), resolved_commit: Some(commit), authority };
        let ready = save_route(first);
        let untimed = save_route(WorkspaceSave { ready_at: None, resolved_commit: None, ..first });
        let uncommitted = save_route(WorkspaceSave { resolved_commit: None, ..first });
        let moved = save_route(WorkspaceSave { sandbox: other, ..first });
        let again = save_route(WorkspaceSave { stored_status: WorkspaceStatus::Ready, ..first });
        let removing = save_route(WorkspaceSave { status: WorkspaceStatus::Removing, owner: other, ..first });
        let skipped = save_route(WorkspaceSave { revision: 6, ..first });
        let last = save_route(WorkspaceSave { expected: u64::MAX, stored_revision: u64::MAX, ..save });
        assert((ready matches SaveRoute::AppendReady { event_at, resolved_commit } && event_at == at && resolved_commit == commit) && untimed is ReadyTimeMissing && uncommitted is CommitMissing && (moved is Conflict <==> other@ != save.sandbox@) && (again is Publish <==> authority) && (removing is Replace <==> !authority) && skipped is Conflict && last is Conflict); // checks save_route_rule as workspace-row-save with workspaces_client::the_first_ready_is_written_with_its_event in workspaces::workspace_rules_keep_every_column_and_save_route
    }

    pub fn another_shard_revision_or_copy_is_not_claimed(row: Ghost<StoredCandidate>, observed: Ghost<spec_fn(CandidateField) -> int>, scope: Ghost<Set<int>>) {
        let plan = candidate_plan();
        let ghost exact = StoredCandidate { cell: |field: CandidateField| StoredCell::One(observed@(field)), fields: Set::empty() };
        assert((candidate_selected(plan, exact, observed@, scope@) <==> scope@.contains(observed@(CandidateField::Shard))) && (candidate_selected(plan, row@, observed@, scope@) ==> (row@.cell)(CandidateField::RecordWork) == StoredCell::One(observed@(CandidateField::RecordWork)) && (row@.cell)(CandidateField::RecordRevision) == StoredCell::One(observed@(CandidateField::RecordRevision)) && !((row@.cell)(CandidateField::Shard) is Many) && !row@.fields.contains("channel_reuse_cleanup_execution"@))); // checks candidate_rule as workspaces-candidate with workspaces_client::another_shard_revision_or_copy_is_not_claimed in workspaces::a_scoped_claim_keeps_its_exact_document
    }

    pub fn every_column_of_a_workspace_row_counts() {
        let all = WorkspaceRowColumns { texts: true, shard: true, origin_index: true, origin_launch: true, origin_operation: true, removed_at: true, lease_expiry: true, counters: true };
        let exact = workspace_row_agrees(all);
        let texts = workspace_row_agrees(WorkspaceRowColumns { texts: false, ..all });
        let shard = workspace_row_agrees(WorkspaceRowColumns { shard: false, ..all });
        let origin_index = workspace_row_agrees(WorkspaceRowColumns { origin_index: false, ..all });
        let origin_launch = workspace_row_agrees(WorkspaceRowColumns { origin_launch: false, ..all });
        let origin_operation = workspace_row_agrees(WorkspaceRowColumns { origin_operation: false, ..all });
        let removed_at = workspace_row_agrees(WorkspaceRowColumns { removed_at: false, ..all });
        let lease_expiry = workspace_row_agrees(WorkspaceRowColumns { lease_expiry: false, ..all });
        let counters = workspace_row_agrees(WorkspaceRowColumns { counters: false, ..all });
        assert(exact && !texts && !shard && !origin_index && !origin_launch && !origin_operation && !removed_at && !lease_expiry && !counters); // checks workspace_row_rule as workspace-row-agreement with workspaces_client::every_column_of_a_workspace_row_counts in joined_evidence::one_foreign_column_refuses_a_workspace_row
    }
}
