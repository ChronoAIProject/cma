verus! {
    pub open spec fn persisted_journal_rule(
        has_witness: bool, receipts: Option<usize>, cleanup: Option<usize>,
    ) -> bool {
        (receipts, cleanup) == (Some(0usize), Some(0usize)) && !has_witness
    }

    pub open spec fn effect_journal_rule(
        no_original: bool, no_recoveries: bool, no_cleanup_time: bool, no_order: bool,
        persisted_empty: bool,
    ) -> bool {
        !( !no_original || !no_recoveries || !no_cleanup_time || !no_order || !persisted_empty )
    }

    pub open spec fn undispatched_no_open_rule(no_runtime_effects: bool, journal_is_empty: bool) -> bool {
        !( !no_runtime_effects || !journal_is_empty )
    }

    pub open spec fn control_eligibility_rule(
        agent_operation: Option<&str>, parent_operation: Option<&str>, parent_available: bool,
        profile_matches: bool, worktree_unmaterialized: bool, no_open_record: bool,
    ) -> bool {
        no_open_record && worktree_unmaterialized && profile_matches && parent_available
            && agent_operation.is_some() && parent_operation.is_some()
            && agent_operation.unwrap()@ == parent_operation.unwrap()@
    }

    pub open spec fn workspace_stop_rule(
        state: WorkspaceState, local_claim: bool, result: StopGate,
    ) -> bool {
        &&& ((result == StopGate::Allowed) <==> (state == WorkspaceState::Available))
        &&& ((result == StopGate::RequireUndispatched) <==> (state == WorkspaceState::Preparing && local_claim))
    }

    pub open spec fn control_publication_rule(
        status: ControlStatus, paused: bool, no_runtime: bool, undispatched: bool, result: PublicationPlan,
    ) -> bool {
        let offline = paused && no_runtime;
        &&& ((result == PublicationPlan::Stop) <==> (status == ControlStatus::Stopping && undispatched))
        &&& ((result == PublicationPlan::OfflineDelete) <==> (status == ControlStatus::Deleting && offline))
        &&& ((result == PublicationPlan::UndispatchedDelete) <==> (status == ControlStatus::Deleting && !offline && undispatched))
    }

    pub open spec fn offline_fence_rule(observed: Option<i64>, result: Option<u64>) -> bool {
        let positive = observed.is_some() && observed.unwrap() > 0;
        match result {
            Some(fence) => positive && fence as int == observed.unwrap() as int,
            None => !positive,
        }
    }

    pub open spec fn offline_materialization_rule(
        target: OfflineTarget, ready: Option<ReadyWitness>, pinned: Option<PinnedOpenWitness>,
        result: Option<&str>,
    ) -> bool {
        let ready_matches = ready.is_some() && ready.unwrap().agent@ == target.agent@
            && ready.unwrap().path@ == target.path@;
        let pinned_matches = pinned.is_some() && pinned.unwrap().agent@ == target.agent@
            && pinned.unwrap().workspace@ == target.workspace@
            && pinned.unwrap().worktree@ == target.worktree@;
        match result {
            Some(key) => if ready_matches {
                key@ == ready.unwrap().key@
            } else {
                pinned_matches && key@ == pinned.unwrap().key@
            },
            None => !ready_matches && !pinned_matches,
        }
    }

    pub open spec fn offline_delete_rule(
        key: Option<&str>, no_open: bool, workspace_control: bool, unclaimed_manual: bool,
    ) -> bool {
        (key.is_none() && !no_open) ==> (workspace_control && unclaimed_manual)
    }

    pub open spec fn local_stop_guard_rule(
        eligible: bool, stopping: bool, observed_revision: u64, claimed_revision: u64,
        same_lease: bool, stop_lease: bool, executing: bool,
    ) -> bool {
        (eligible && stopping) && (same_lease && stop_lease && executing)
            && claimed_revision == observed_revision
    }
}
