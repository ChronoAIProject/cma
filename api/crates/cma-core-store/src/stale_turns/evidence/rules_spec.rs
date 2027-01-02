use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn holds_text(stored: Option<&str>, value: Seq<char>) -> bool {
    stored matches Some(text) && text@ == value
}

pub open spec fn probe_key_rule(bytes: usize, usable: bool) -> bool {
    usable <==> 1 <= bytes <= 256
}

pub open spec fn message_is_due(row: ProbeRow<'_>) -> bool {
    ||| row.age >= 900
    ||| row.age >= 15 && holds_text(row.delivery, "dispatch_fenced"@)
    ||| holds_text(row.delivery, "recovery_required"@)
}

pub open spec fn stop_is_due(row: ProbeRow<'_>) -> bool {
    &&& row.age >= 15
    &&& holds_text(row.status, "in_progress"@)
    &&& (holds_text(row.delivery, "dispatch_fenced"@) || holds_text(row.delivery, "write_confirmed"@))
    &&& row.cancelled_turn == Some(row.turn)
    &&& (row.target matches Some(response) && response@ != row.id@)
}

pub open spec fn probe_selection_rule(row: ProbeRow<'_>, selection: ProbeSelection<'_>) -> bool {
    &&& (selection is Response <==> row.kind@ == "message"@ && message_is_due(row))
    &&& (selection is Stop <==> row.kind@ == "interrupt"@ && stop_is_due(row))
    &&& (selection matches ProbeSelection::Stop { response } ==> row.target == Some(response))
}

pub open spec fn early_hold_rule(
    status: Option<&str>, send: OpenSend, can_ask: bool, hold: Option<HoldReason>,
) -> bool {
    let probed = send is Received || (can_ask && !(send is Closed));
    hold == if holds_text(status, "waiting_action"@) {
        Some(HoldReason::ApprovalPending)
    } else if probed {
        None
    } else {
        Some(HoldReason::DeliveryUncertain)
    }
}

pub open spec fn same_identity(left: TurnIdentity<'_>, right: TurnIdentity<'_>) -> bool {
    &&& left.command@ == right.command@
    &&& left.agent@ == right.agent@
    &&& left.turn == right.turn
    &&& left.generation == right.generation
}

pub open spec fn response_is_terminal(status: AgentResponseStatus) -> bool {
    status is Completed || status is Failed || status is Cancelled
}

pub open spec fn response_hold_rule(
    candidate: TurnIdentity<'_>, response: ResponseEvidence<'_>, hold: Option<HoldReason>,
) -> bool {
    hold == if response_is_terminal(response.status) {
        Some(HoldReason::CanonicalResult)
    } else if response.dispatch is None {
        Some(HoldReason::DeliveryUncertain)
    } else if !(response.kind@ == "send_message"@ && response.command@ == candidate.command@ && response.agent@ == candidate.agent@
        && same_identity(response.dispatch->0, candidate)) {
        Some(HoldReason::IdentityChanged)
    } else if response.status is WaitingAction {
        Some(HoldReason::ApprovalPending)
    } else {
        None
    }
}

pub open spec fn agent_hold_rule(turn: u64, generation: u64, agent: AgentEvidence, hold: Option<HoldReason>) -> bool {
    hold == if !(agent.response is InProgress && agent.delivery_allows_probe) {
        Some(HoldReason::DeliveryUncertain)
    } else if !(agent.active_turn == Some(turn) && agent.generation == Some(generation) && agent.owner_matches) {
        Some(HoldReason::IdentityChanged)
    } else if agent.status is WaitingApproval {
        Some(HoldReason::ApprovalPending)
    } else if !(agent.status is Working) || agent.operation_blocks {
        Some(HoldReason::AgentControlPending)
    } else {
        None
    }
}

pub open spec fn parent_hold_rule(parent: ParentEvidence<'_>, hold: Option<HoldReason>) -> bool {
    hold == if !(parent.owner@ == parent.agent_owner@ && parent.status is Active && !parent.credential_pending
        && !parent.operation_in_flight) {
        Some(HoldReason::ParentControlPending)
    } else if !parent.boot_known {
        Some(HoldReason::RuntimeIdentityUnavailable)
    } else {
        None
    }
}

pub open spec fn checkpoint_hold_rule(
    checkpoint: Option<CheckpointEvidence>, for_terminal: bool, hold: Option<HoldReason>,
) -> bool {
    hold == match checkpoint {
        Some(retained) => if retained.matches_agent && (retained.assembling ==> for_terminal && retained.sealed) {
            None
        } else {
            Some(HoldReason::OutputUncommitted)
        },
        None => None,
    }
}

pub open spec fn input_is_unacknowledged(
    age: u64, for_terminal: bool, awaiting_input: bool, operation: Option<OpenSend>, checkpoint: Option<CheckpointEvidence>,
) -> bool {
    &&& (age >= 15 || operation == Some(OpenSend::Unclear))
    &&& for_terminal
    &&& awaiting_input
    &&& (checkpoint matches Some(retained) && retained.sealed && !retained.assembling)
}

pub open spec fn quiet_turn_rule(
    age: u64, stop_requested: bool, for_terminal: bool, awaiting_input: bool,
    operation: Option<OpenSend>, checkpoint: Option<CheckpointEvidence>, quiet: TurnQuiet,
) -> bool {
    quiet == if age >= 900 || stop_requested {
        TurnQuiet::Quiet { prewrite_only: false }
    } else if input_is_unacknowledged(age, for_terminal, awaiting_input, operation, checkpoint) {
        TurnQuiet::Quiet { prewrite_only: true }
    } else {
        TurnQuiet::Progressing
    }
}

pub open spec fn hold_name_rule(reason: HoldReason, name: &str) -> bool {
    name@ == match reason {
        HoldReason::CanonicalResult => "canonical_result"@,
        HoldReason::DeliveryUncertain => "delivery_uncertain"@,
        HoldReason::IdentityChanged => "identity_changed"@,
        HoldReason::ApprovalPending => "approval_pending"@,
        HoldReason::AgentControlPending => "agent_control_pending"@,
        HoldReason::ParentControlPending => "parent_control_pending"@,
        HoldReason::RuntimeIdentityUnavailable => "runtime_identity_unavailable"@,
        HoldReason::OutputUncommitted => "output_uncommitted"@,
    }
}

pub open spec fn newest_delivery_rule(observed: Option<&str>, dispatched: Option<&str>, delivery: Option<&str>) -> bool {
    &&& (observed is Some ==> delivery == observed)
    &&& (observed is None ==> delivery == dispatched)
}

pub open spec fn stop_check_rule(requested: bool, seal_exists: bool, row: StopRow, next: StopCheck) -> bool {
    &&& (next is Passed <==> !requested || (seal_exists && row == StopRow::Read { is_requested_stop: true }))
    &&& (next is ReadControl <==> requested && seal_exists && row is Unread)
    &&& (next matches StopCheck::Hold(reason) ==> if seal_exists && row is Missing {
        reason is IdentityChanged
    } else {
        reason is AgentControlPending
    })
}

pub open spec fn unconfirmed_turn_rule(for_terminal: bool, not_received: bool, turn: Option<u64>, looks_past: Option<u64>) -> bool {
    looks_past == if for_terminal && not_received { turn } else { None }
}

/// A stored field as a query reads it.
pub enum QueriedText {
    /// Missing, null or a value of another type.
    NoText,
    One(Seq<char>),
    /// An array, by the texts in it.
    Many(Set<Seq<char>>),
}

/// A query on an array holds when any element holds.
pub open spec fn query_finds(stored: QueriedText, text: Seq<char>) -> bool {
    match stored {
        QueriedText::NoText => false,
        QueriedText::One(stored) => stored == text,
        QueriedText::Many(stored) => stored.contains(text),
    }
}

/// A stored command of the same Agent. `is_stop` tells the stop under investigation.
pub struct StoredControl {
    pub status: QueriedText,
    pub kind: QueriedText,
    pub is_stop: bool,
    /// The turn that the control targets. A missing field is an empty list.
    pub target_turn: StoredCell,
    /// The dispatch is missing, null or a list with a null.
    pub without_dispatch: bool,
}

/// A Stop of this turn that was never sent itself.
pub open spec fn waits_for_turn(control: StoredControl, turn: int) -> bool {
    &&& query_finds(control.kind, "interrupt"@)
    &&& cell_matches(control.target_turn, turn)
    &&& control.without_dispatch
}

pub open spec fn control_is_selected(plan: OtherControls, control: StoredControl) -> bool {
    &&& (query_finds(control.status, plan.open@[0]@) || query_finds(control.status, plan.open@[1]@)
        || query_finds(control.status, plan.open@[2]@))
    &&& !query_finds(control.kind, plan.except_kind@)
    &&& !(plan.except_stop && control.is_stop)
    &&& !(plan.except_waiting is Some && query_finds(control.kind, plan.except_waiting->0.kind@)
        && cell_matches(control.target_turn, plan.except_waiting->0.turn as int) && control.without_dispatch)
}

pub open spec fn other_controls_rule(stop_requested: bool, unconfirmed_turn: Option<u64>, plan: OtherControls) -> bool {
    forall |control: StoredControl| #[trigger] control_is_selected(plan, control) <==> {
        &&& (query_finds(control.status, "waiting_action"@) || query_finds(control.status, "in_progress"@)
            || query_finds(control.status, "queued"@))
        &&& !query_finds(control.kind, "message"@)
        &&& (control.is_stop ==> !stop_requested)
        &&& !(unconfirmed_turn is Some && unconfirmed_turn->0 <= i64::MAX && waits_for_turn(control, unconfirmed_turn->0 as int))
    }
}

pub open spec fn other_control_hold_rule(found: bool, hold: Option<HoldReason>) -> bool {
    &&& (found ==> hold == Some(HoldReason::AgentControlPending))
    &&& (!found ==> hold is None)
}

pub open spec fn observation_holds(action: ObserveAction, reason: Seq<char>) -> bool {
    action matches ObserveAction::Hold(name) && name@ == reason
}

pub open spec fn observation_hold_or(
    action: ObserveAction, next: ObserveAction, reason: Option<HoldReason>,
) -> bool {
    match reason {
        Some(reason) => action matches ObserveAction::Hold(name) && hold_name_rule(reason, name),
        None => action == next,
    }
}

pub open spec fn observe_turn_rule(step: ObserveStep<'_>, action: ObserveAction) -> bool {
    match step {
        ObserveStep::Reading(matches) =>
            if matches { action is ReadCommand } else { action is InvalidReading },
        ObserveStep::CommandRow(found) =>
            if found { action is DecodeCommand } else { observation_holds(action, "command_unavailable"@) },
        ObserveStep::Response { candidate, evidence } =>
            exists|reason: Option<HoldReason>| #[trigger] response_hold_rule(candidate, evidence, reason)
                && observation_hold_or(action, ObserveAction::ReadAgent, reason),
        ObserveStep::AgentRow(found) =>
            if found { action is DecodeAgent } else { observation_holds(action, "agent_unavailable"@) },
        ObserveStep::Agent { turn, generation, evidence } =>
            exists|reason: Option<HoldReason>| #[trigger] agent_hold_rule(turn, generation, evidence, reason)
                && observation_hold_or(action, ObserveAction::CheckStop, reason),
        ObserveStep::Stop { requested, seal, row } =>
            if !requested {
                action is ReadControls
            } else if !seal {
                observation_holds(action, "agent_control_pending"@)
            } else {
                match row {
                    StopRow::Unread => action is ReadStop,
                    StopRow::Missing => observation_holds(action, "identity_changed"@),
                    StopRow::Read { is_requested_stop } => if is_requested_stop {
                        action is ReadControls
                    } else {
                        observation_holds(action, "agent_control_pending"@)
                    },
                }
            },
        ObserveStep::OtherControls { found, conversation_present } =>
            if found {
                observation_holds(action, "agent_control_pending"@)
            } else if !conversation_present {
                observation_holds(action, "identity_changed"@)
            } else {
                action is ReadParent
            },
        ObserveStep::ParentRow(found) =>
            if found { action is DecodeParent } else { observation_holds(action, "parent_unavailable"@) },
        ObserveStep::Parent(parent) =>
            exists|reason: Option<HoldReason>| #[trigger] parent_hold_rule(parent, reason)
                && observation_hold_or(action, ObserveAction::ReadCheckpoint, reason),
        ObserveStep::Checkpoint { retained, terminal } =>
            exists|reason: Option<HoldReason>| #[trigger] checkpoint_hold_rule(retained, terminal, reason)
                && observation_hold_or(action, ObserveAction::ReadHistory, reason),
        ObserveStep::History(progress) => match progress {
            Ok(age) => action == ObserveAction::DecideQuiet(age),
            Err(reason) => observation_holds(action, reason@),
        },
        ObserveStep::Quiet { age, stop_requested, terminal, awaiting_input, operation, retained } => {
            let quiet = match action {
                ObserveAction::Quiet { prewrite_only } => TurnQuiet::Quiet { prewrite_only },
                _ => TurnQuiet::Progressing,
            };
            &&& (action is Quiet || action is Progressing)
            &&& quiet_turn_rule(age, stop_requested, terminal, awaiting_input, operation, retained, quiet)
        },
    }
}

}
