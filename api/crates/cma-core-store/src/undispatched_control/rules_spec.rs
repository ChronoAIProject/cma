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
}
