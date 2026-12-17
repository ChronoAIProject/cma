#[cfg(test)]
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rejection {
    Missing(&'static str),
    Contradicted(&'static str),
}

pub(super) type Check = Result<(), Rejection>;

pub(super) fn observe<T>(value: Option<T>, key: &'static str) -> Result<T, Rejection> {
    value.ok_or(Rejection::Missing(key))
}

pub(super) fn require(condition: bool, key: &'static str) -> Check {
    if condition {
        Ok(())
    } else {
        Err(Rejection::Contradicted(key))
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct WorkspaceRecreation<'a> {
    pub(crate) old_ref: Option<&'a str>,
    pub(crate) new_ref: Option<&'a str>,
    pub(crate) removed_ref: Option<&'a str>,
    pub(crate) cleanup_ref: Option<&'a str>,
    pub(crate) retained_ref: Option<&'a str>,
    pub(crate) marker_before: Option<&'a str>,
    pub(crate) marker_after: Option<&'a str>,
    pub(crate) recreated_after_ns: Option<u128>,
    pub(crate) approved_tolerance_ns: Option<u128>,
    pub(crate) old_directory_present: Option<bool>,
    pub(crate) new_directory_present: Option<bool>,
    pub(crate) stuck_removing: Option<u64>,
}

#[cfg(test)]
pub(crate) fn workspace_recreation(o: &WorkspaceRecreation<'_>) -> Check {
    let old = observe(o.old_ref, "old_workspace_ref")?;
    let new = observe(o.new_ref, "new_workspace_ref")?;
    require(old != new, "distinct_workspace_lineage")?;
    require(
        observe(o.removed_ref, "removed_workspace_ref")? == old
            && observe(o.cleanup_ref, "cleanup_workspace_ref")? == old
            && observe(o.retained_ref, "retained_workspace_ref")? == new,
        "cleanup_targets_old_lineage",
    )?;
    let elapsed = observe(o.recreated_after_ns, "recreate_gap")?;
    let tolerance = observe(o.approved_tolerance_ns, "scenario_offset_tolerance")?;
    require(
        elapsed < 100_000_000 && elapsed.abs_diff(10_000_000) <= tolerance,
        "recreate_gap",
    )?;
    require(
        !observe(o.old_directory_present, "old_directory_present")?,
        "old_directory_absent",
    )?;
    require(
        observe(o.new_directory_present, "new_directory_present")?,
        "new_directory_retained",
    )?;
    require(
        observe(o.stuck_removing, "stuck_removing_count")? == 0,
        "stuck_removing_count",
    )?;
    require(
        observe(o.marker_before, "new_marker_sha256_before")?
            == observe(o.marker_after, "new_marker_sha256_after")?,
        "replacement_marker_preserved",
    )
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct OfflineRemoval<'a> {
    pub(crate) removed_ref: Option<&'a str>,
    pub(crate) tombstone_ref: Option<&'a str>,
    pub(crate) consumed_ref: Option<&'a str>,
    pub(crate) actual_runtime_calls: Option<u64>,
    pub(crate) actual_revives: Option<u64>,
    pub(crate) terminal_removed: Option<bool>,
    pub(crate) old_directory_after_revive: Option<bool>,
}

#[cfg(test)]
pub(crate) fn offline_removal(o: &OfflineRemoval<'_>) -> Check {
    require(
        observe(o.actual_runtime_calls, "offline_runtime_rpc_count")? == 0,
        "offline_runtime_rpc_count",
    )?;
    require(
        observe(o.actual_revives, "offline_revive_count")? == 0,
        "offline_revive_count",
    )?;
    let removed = observe(o.removed_ref, "removed_workspace_ref")?;
    require(
        observe(o.tombstone_ref, "tombstone_workspace_ref")? == removed
            && observe(o.consumed_ref, "consumed_workspace_ref")? == removed,
        "lineage_tombstone_consumed",
    )?;
    require(
        observe(o.terminal_removed, "terminal_removed")?,
        "terminal_removed",
    )?;
    require(
        !observe(o.old_directory_after_revive, "old_directory_after_revive")?,
        "old_directory_after_revive",
    )
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StartTerminal {
    Failed,
    Deleted,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FirstCommandTerminal {
    Failed,
    Interrupted,
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct StartRollback<'a> {
    pub(crate) agent_ref: Option<&'a str>,
    pub(crate) starting_agent_ref: Option<&'a str>,
    pub(crate) first_command_ref: Option<&'a str>,
    pub(crate) settled_command_ref: Option<&'a str>,
    pub(crate) first_command_disposition: Option<FirstCommandTerminal>,
    pub(crate) terminal: Option<StartTerminal>,
    pub(crate) physical_before_commit: Option<bool>,
    pub(crate) residual_slot_pids: Option<u64>,
    pub(crate) residual_worktrees: Option<u64>,
    pub(crate) stuck_operations: Option<u64>,
    pub(crate) delete_to_terminal_ns: Option<u128>,
}

#[cfg(test)]
pub(crate) fn start_rollback(o: &StartRollback<'_>, terminal: StartTerminal) -> Check {
    require(
        observe(o.agent_ref, "agent_ref")? == observe(o.starting_agent_ref, "starting_agent_ref")?,
        "original_starting_observed",
    )?;
    require(
        observe(o.physical_before_commit, "physical_before_commit")?,
        "physical_before_commit",
    )?;
    require(
        observe(o.residual_slot_pids, "residual_slot_pid_count")? == 0,
        "residual_slot_pid_count",
    )?;
    require(
        observe(o.residual_worktrees, "residual_worktree_count")? == 0,
        "residual_worktree_count",
    )?;
    require(
        observe(o.stuck_operations, "stuck_operation_count")? == 0,
        "stuck_operation_count",
    )?;
    require(
        observe(o.terminal, "agent_terminal")? == terminal,
        "agent_terminal",
    )?;
    let command_terminal = match terminal {
        StartTerminal::Failed => FirstCommandTerminal::Failed,
        StartTerminal::Deleted => FirstCommandTerminal::Interrupted,
    };
    require(
        observe(o.first_command_ref, "first_command_ref")?
            == observe(o.settled_command_ref, "settled_first_command_ref")?
            && observe(o.first_command_disposition, "first_command_state")? == command_terminal,
        "original_first_command_settled",
    )?;
    if terminal == StartTerminal::Deleted {
        require(
            observe(o.delete_to_terminal_ns, "delete_to_deleted")? <= 3_000_000_000,
            "delete_to_deleted",
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TurnTimeline {
    pub(crate) dispatch: Option<u128>,
    pub(crate) durable_admitted: Option<u128>,
    pub(crate) interrupt_dispatch: Option<u128>,
    pub(crate) turn_interrupted: Option<u128>,
    pub(crate) agent_ready: Option<u128>,
}

#[cfg(test)]
fn elapsed(start: u128, end: u128, name: &'static str) -> Result<u128, Rejection> {
    end.checked_sub(start).ok_or(Rejection::Contradicted(name))
}

#[cfg(test)]
impl TurnTimeline {
    pub(crate) fn admission_ns(&self) -> Result<u128, Rejection> {
        elapsed(
            observe(self.dispatch, "dispatch")?,
            observe(self.durable_admitted, "durable_admitted")?,
            "turn_admit",
        )
    }

    pub(crate) fn interrupt_ns(&self) -> Result<u128, Rejection> {
        let start = observe(self.interrupt_dispatch, "interrupt_dispatch")?;
        let interrupted = observe(self.turn_interrupted, "turn_interrupted")?;
        let ready = observe(self.agent_ready, "agent_ready")?;
        elapsed(start, interrupted, "turn_interrupted")?;
        elapsed(start, ready, "agent_ready")?;
        elapsed(start, interrupted.max(ready), "turn_interrupt")
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TurnInterruption<'a> {
    pub(crate) target_turn: Option<&'a str>,
    pub(crate) interrupted_turn: Option<&'a str>,
    pub(crate) original_session: Option<&'a str>,
    pub(crate) next_session: Option<&'a str>,
    pub(crate) next_turn: Option<&'a str>,
    pub(crate) next_response_ok: Option<bool>,
    pub(crate) tool_active: Option<bool>,
    pub(crate) remaining_tool_pids: Option<u64>,
    pub(crate) interrupted_events: Option<u64>,
    pub(crate) post_cutoff_tokens: Option<u64>,
}

#[cfg(test)]
pub(crate) fn turn_interruption(o: &TurnInterruption<'_>, timeline: &TurnTimeline) -> Check {
    let turn = observe(o.target_turn, "target_turn_ref")?;
    require(
        observe(o.interrupted_turn, "interrupted_turn_ref")? == turn
            && observe(o.interrupted_events, "interrupted_event_count")? == 1,
        "exactly_one_original_turn_interrupted",
    )?;
    require(
        observe(o.tool_active, "tool_active_before")?,
        "tool_active_before",
    )?;
    require(
        observe(o.remaining_tool_pids, "tool_pid_count_after")? == 0,
        "tool_pid_count_after",
    )?;
    require(
        observe(o.post_cutoff_tokens, "post_cutoff_tokens")? == 0,
        "post_cutoff_tokens",
    )?;
    require(
        timeline.interrupt_ns()? <= 5_000_000_000,
        "turn_interrupt_cap",
    )?;
    require(
        observe(o.original_session, "original_session_ref")?
            == observe(o.next_session, "next_session_ref")?
            && observe(o.next_turn, "next_turn_ref")? != turn
            && observe(o.next_response_ok, "next_response_ok")?,
        "next_turn_in_original_session",
    )
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct StopRestart<'a> {
    pub(crate) home_before: Option<&'a str>,
    pub(crate) home_after: Option<&'a str>,
    pub(crate) context_before: Option<&'a str>,
    pub(crate) context_after: Option<&'a str>,
    pub(crate) first_command_ref: Option<&'a str>,
    pub(crate) unfinished_before: Option<&'a BTreeSet<String>>,
    pub(crate) interrupted_in_stop: Option<&'a BTreeSet<String>>,
    pub(crate) unfinished_after: Option<&'a BTreeSet<String>>,
    pub(crate) post_stop_pids: Option<u64>,
    pub(crate) writer_size_before: Option<u64>,
    pub(crate) writer_size_after: Option<u64>,
    pub(crate) marker_before: Option<&'a str>,
    pub(crate) marker_after: Option<&'a str>,
    pub(crate) restart_conflicts: Option<u64>,
}

#[cfg(test)]
pub(crate) fn stop_restart(o: &StopRestart<'_>) -> Check {
    require(
        observe(o.post_stop_pids, "post_stop_pid_count")? == 0,
        "post_stop_pid_count",
    )?;
    require(
        observe(o.writer_size_before, "writer_size_before_followup")?
            == observe(o.writer_size_after, "writer_size_after_followup")?
            && observe(o.marker_before, "marker_sha256_before_followup")?
                == observe(o.marker_after, "marker_sha256_after_followup")?,
        "writer_stays_quiescent",
    )?;
    let before = observe(o.unfinished_before, "unfinished_command_ids_before")?;
    require(
        before.contains(observe(o.first_command_ref, "first_command_ref")?)
            && before
                == observe(
                    o.interrupted_in_stop,
                    "commands_interrupted_in_stop_transaction",
                )?
            && observe(o.unfinished_after, "unfinished_command_ids_after")?.is_empty(),
        "atomic_command_settlement",
    )?;
    require(
        observe(o.home_before, "home_ref_before")? == observe(o.home_after, "home_ref_after")?
            && observe(o.context_before, "context_sha256_before")?
                == observe(o.context_after, "context_sha256_after")?,
        "restart_retains_home_and_context",
    )?;
    require(
        observe(o.restart_conflicts, "restart_http_409_count")? == 0,
        "restart_http_409_count",
    )
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct GatewayUnbind<'a> {
    pub(crate) target_binding: Option<&'a str>,
    pub(crate) ingress_binding: Option<&'a str>,
    pub(crate) active_before: Option<&'a BTreeSet<String>>,
    pub(crate) active_after: Option<&'a BTreeSet<String>>,
    pub(crate) connections_before: Option<&'a BTreeSet<String>>,
    pub(crate) connections_after: Option<&'a BTreeSet<String>>,
    pub(crate) permitted_replacement: Option<&'a str>,
    pub(crate) elapsed_ns: Option<u128>,
    pub(crate) failures_503: Option<u64>,
}

#[cfg(test)]
pub(crate) fn gateway_unbind(o: &GatewayUnbind<'_>) -> Check {
    let target = observe(o.target_binding, "target_binding_ref")?;
    let before = observe(o.active_before, "active_binding_ids_before")?;
    let after = observe(o.active_after, "active_binding_ids_after")?;
    require(
        observe(o.ingress_binding, "signed_ingress_binding_ref")? == target
            && before.contains(target),
        "actual_signed_ingress_on_target",
    )?;
    require(!after.contains(target), "old_binding_inactive")?;
    let mut expected = before.clone();
    expected.remove(target);
    if let Some(replacement) = o.permitted_replacement {
        require(
            replacement != target && expected.insert(replacement.into()),
            "distinct_permitted_replacement",
        )?;
    }
    require(*after == expected, "only_target_binding_changed")?;
    require(
        observe(o.connections_before, "connection_ids_before")?
            == observe(o.connections_after, "connection_ids_after")?,
        "shared_connections_preserved",
    )?;
    require(
        observe(o.elapsed_ns, "unbind")? <= 5_000_000_000,
        "gateway_unbind_cap",
    )?;
    require(
        observe(o.failures_503, "gateway_503_count")? == 0,
        "gateway_503_count",
    )
}
