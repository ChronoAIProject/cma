use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_core_store::stale_turns::evidence::rules::*;
use cma_core_store::workspaces::rules::StoredCell;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

verus! {
    pub fn an_empty_or_long_key_is_not_probed(bytes: usize) {
        let any = key_is_usable(bytes);
        let empty = key_is_usable(0);
        let longest = key_is_usable(256);
        let longer = key_is_usable(257);
        assert((any ==> bytes <= 256) && !empty && longest && !longer); // checks probe_key_rule as stale-evidence-key with stale_turn_evidence_client::an_empty_or_long_key_is_not_probed in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn only_a_due_message_or_exact_stop_is_probed(row: ProbeRow<'_>, response: &str) {
        proof {
            reveal_strlit("message");
            reveal_strlit("interrupt");
            reveal_strlit("dispatch_fenced");
            reveal_strlit("write_confirmed");
            reveal_strlit("recovery_required");
        }
        let message = ProbeRow { kind: "message", age: 15, delivery: Some("dispatch_fenced"), ..row };
        let fenced = probe_selection(message);
        let early = probe_selection(ProbeRow { age: 14, ..message });
        let confirmed = probe_selection(ProbeRow { age: 899, delivery: Some("write_confirmed"), ..message });
        let idle = probe_selection(ProbeRow { age: 900, delivery: None, ..message });
        let unclear = probe_selection(ProbeRow { age: 0, delivery: Some("recovery_required"), ..message });
        let stop = ProbeRow { kind: "interrupt", age: 15, delivery: Some("write_confirmed"), status: Some("in_progress"), turn: 21, cancelled_turn: Some(21), target: Some(response), ..row };
        let exact = probe_selection(stop);
        let other = probe_selection(ProbeRow { cancelled_turn: Some(20), ..stop });
        let absent = probe_selection(ProbeRow { target: None, ..stop });
        let ended = probe_selection(ProbeRow { delivery: Some("recovery_required"), ..stop });
        assert(fenced is Response && early is Ignore && confirmed is Ignore && idle is Response && unclear is Response && ended is Ignore && (exact == ProbeSelection::Stop { response } <==> response@ != row.id@) && other is Ignore && absent is Ignore); // checks probe_selection_rule as stale-evidence-selection with stale_turn_evidence_client::only_a_due_message_or_exact_stop_is_probed in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn an_unacknowledged_write_needs_the_terminal_reconciliation(terminal: bool) {
        proof {
            reveal_strlit("waiting_action");
            reveal_strlit("in_progress");
        }
        let approval = early_hold(Some("waiting_action"), OpenSend::Received, terminal);
        let confirmed = early_hold(Some("in_progress"), OpenSend::Received, terminal);
        let fenced = early_hold(Some("in_progress"), OpenSend::Fenced, terminal);
        let unclear = early_hold(None, OpenSend::Unclear, terminal);
        let closed = early_hold(None, OpenSend::Closed, terminal);
        assert(approval == Some(HoldReason::ApprovalPending) && confirmed is None && (fenced is None <==> terminal) && (unclear is None <==> terminal) && closed == Some(HoldReason::DeliveryUncertain)); // checks early_hold_rule as stale-evidence-early with stale_turn_evidence_client::an_unacknowledged_write_needs_the_terminal_reconciliation in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn steer_cannot_stand_in_for_the_original_message() {
        let candidate = TurnIdentity { command: "message", agent: "agent", turn: 8, generation: 2 };
        let reply = ResponseEvidence { status: AgentResponseStatus::InProgress, command: candidate.command, agent: candidate.agent, kind: "steer", dispatch: Some(candidate) };
        let action = response_hold(candidate, reply);
        assert(action == Some(HoldReason::IdentityChanged)); // checks response_hold_rule as stale-evidence-steer-tag with stale_turn_evidence_client::steer_cannot_stand_in_for_the_original_message in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait definition of stale_turns::evidence::rules::response_hold
    }

    pub fn only_the_open_message_of_the_dispatch_goes_on(candidate: TurnIdentity<'_>, agent: &str) {
        let open = ResponseEvidence { status: AgentResponseStatus::InProgress, command: candidate.command, agent: candidate.agent, kind: "send_message", dispatch: Some(candidate) };
        let same = response_hold(candidate, open);
        let moved = response_hold(candidate, ResponseEvidence { dispatch: Some(TurnIdentity { agent, ..candidate }), ..open });
        let control = response_hold(candidate, ResponseEvidence { kind: "interrupt", ..open });
        let unsent = response_hold(candidate, ResponseEvidence { dispatch: None, ..open });
        let waiting = response_hold(candidate, ResponseEvidence { status: AgentResponseStatus::WaitingAction, ..open });
        let done = response_hold(candidate, ResponseEvidence { status: AgentResponseStatus::Failed, dispatch: None, ..open });
        assert(same is None && (moved is None <==> agent@ == candidate.agent@) && control == Some(HoldReason::IdentityChanged) && unsent == Some(HoldReason::DeliveryUncertain) && waiting == Some(HoldReason::ApprovalPending) && done == Some(HoldReason::CanonicalResult)); // checks response_hold_rule as stale-evidence-response with stale_turn_evidence_client::only_the_open_message_of_the_dispatch_goes_on in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn only_the_working_agent_of_the_turn_goes_on(turn: u64, generation: u64, other: u64, blocks: bool) {
        let working = AgentEvidence { response: AgentResponseStatus::InProgress, delivery_allows_probe: true, active_turn: Some(turn), generation: Some(generation), owner_matches: true, status: AgentStatus::Working, operation_blocks: blocks };
        let current = agent_hold(turn, generation, working);
        let moved = agent_hold(turn, generation, AgentEvidence { generation: Some(other), operation_blocks: false, ..working });
        let approval = agent_hold(turn, generation, AgentEvidence { status: AgentStatus::WaitingApproval, ..working });
        let ready = agent_hold(turn, generation, AgentEvidence { status: AgentStatus::Ready, ..working });
        let unsent = agent_hold(turn, generation, AgentEvidence { delivery_allows_probe: false, active_turn: None, ..working });
        assert((current is None <==> !blocks) && (moved is None <==> other == generation) && approval == Some(HoldReason::ApprovalPending) && ready == Some(HoldReason::AgentControlPending) && unsent == Some(HoldReason::DeliveryUncertain)); // checks agent_hold_rule as stale-evidence-agent with stale_turn_evidence_client::only_the_working_agent_of_the_turn_goes_on in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn only_an_idle_active_parent_goes_on(owner: &str, other: &str, boot: bool) {
        let idle = ParentEvidence { owner, agent_owner: owner, status: SandboxStatus::Active, credential_pending: false, operation_in_flight: false, boot_known: boot };
        let current = parent_hold(idle);
        let foreign = parent_hold(ParentEvidence { agent_owner: other, boot_known: true, ..idle });
        let pausing = parent_hold(ParentEvidence { status: SandboxStatus::Pausing, ..idle });
        let rotating = parent_hold(ParentEvidence { credential_pending: true, ..idle });
        let busy = parent_hold(ParentEvidence { operation_in_flight: true, ..idle });
        assert((current is None <==> boot) && (!boot ==> current == Some(HoldReason::RuntimeIdentityUnavailable)) && (foreign is None <==> other@ == owner@) && pausing == Some(HoldReason::ParentControlPending) && rotating == pausing && busy == pausing); // checks parent_hold_rule as stale-evidence-parent with stale_turn_evidence_client::only_an_idle_active_parent_goes_on in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn open_output_needs_a_sealed_terminal_probe(sealed: bool, terminal: bool) {
        let open = CheckpointEvidence { matches_agent: true, assembling: true, sealed };
        let assembling = checkpoint_hold(Some(open), terminal);
        let settled = checkpoint_hold(Some(CheckpointEvidence { assembling: false, ..open }), terminal);
        let foreign = checkpoint_hold(Some(CheckpointEvidence { matches_agent: false, assembling: false, ..open }), terminal);
        let absent = checkpoint_hold(None, terminal);
        assert((assembling is None <==> sealed && terminal) && settled is None && foreign == Some(HoldReason::OutputUncommitted) && absent is None); // checks checkpoint_hold_rule as stale-evidence-checkpoint with stale_turn_evidence_client::open_output_needs_a_sealed_terminal_probe in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn a_short_wait_needs_a_stop_or_unacknowledged_input(terminal: bool) {
        let sealed = CheckpointEvidence { matches_agent: true, assembling: false, sealed: true };
        let idle = quiet_turn(900, false, false, false, None, None);
        let stop = quiet_turn(0, true, false, false, None, None);
        let input = quiet_turn(15, false, terminal, true, Some(OpenSend::Fenced), Some(sealed));
        let early = quiet_turn(14, false, terminal, true, Some(OpenSend::Fenced), Some(sealed));
        let ended = quiet_turn(0, false, terminal, true, Some(OpenSend::Unclear), Some(sealed));
        let open = quiet_turn(899, false, terminal, true, Some(OpenSend::Unclear), Some(CheckpointEvidence { assembling: true, ..sealed }));
        let answered = quiet_turn(899, false, terminal, false, Some(OpenSend::Unclear), Some(sealed));
        assert(idle == TurnQuiet::Quiet { prewrite_only: false } && stop == idle && (terminal ==> input == TurnQuiet::Quiet { prewrite_only: true }) && (!terminal ==> input is Progressing) && ended == input && early is Progressing && open is Progressing && answered is Progressing); // checks quiet_turn_rule as stale-evidence-quiet with stale_turn_evidence_client::a_short_wait_needs_a_stop_or_unacknowledged_input in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn a_hold_keeps_its_reported_reason() {
        let result = hold_name(HoldReason::CanonicalResult);
        let output = hold_name(HoldReason::OutputUncommitted);
        assert(result@ == "canonical_result"@ && output@ == "output_uncommitted"@); // checks hold_name_rule as stale-evidence-name with stale_turn_evidence_client::a_hold_keeps_its_reported_reason in stale_turn_evidence::evidence_rules_keep_every_probe_hold_and_wait
    }

    pub fn the_observed_delivery_counts_first(observed: &str, dispatched: &str) {
        let both = newest_delivery(Some(observed), Some(dispatched));
        let sent = newest_delivery(None, Some(dispatched));
        let none = newest_delivery(None, None);
        assert(both == Some(observed) && sent == Some(dispatched) && none is None); // checks newest_delivery_rule as stale-evidence-delivery with stale_turn_evidence_client::the_observed_delivery_counts_first in stale_turn_evidence::a_stop_and_every_other_control_hold_the_turn
    }

    pub fn only_the_exact_stop_under_a_seal_passes() {
        let free = stop_check(false, false, StopRow::Unread);
        let unsealed = stop_check(true, false, StopRow::Unread);
        let unread = stop_check(true, true, StopRow::Unread);
        let missing = stop_check(true, true, StopRow::Missing);
        let other = stop_check(true, true, StopRow::Read { is_requested_stop: false });
        let exact = stop_check(true, true, StopRow::Read { is_requested_stop: true });
        assert(free is Passed && unsealed == StopCheck::Hold(HoldReason::AgentControlPending) && unread is ReadControl && missing == StopCheck::Hold(HoldReason::IdentityChanged) && other == StopCheck::Hold(HoldReason::AgentControlPending) && exact is Passed); // checks stop_check_rule as stale-evidence-stop with stale_turn_evidence_client::only_the_exact_stop_under_a_seal_passes in stale_turn_evidence::a_stop_and_every_other_control_hold_the_turn
    }

    pub fn only_an_unreceived_send_looks_past_its_stop(turn: u64) {
        let asked = unconfirmed_turn(true, true, Some(turn));
        let observed = unconfirmed_turn(false, true, Some(turn));
        let received = unconfirmed_turn(true, false, Some(turn));
        let idle = unconfirmed_turn(true, true, None);
        assert(asked == Some(turn) && observed is None && received is None && idle is None); // checks unconfirmed_turn_rule as stale-evidence-unconfirmed with stale_turn_evidence_client::only_an_unreceived_send_looks_past_its_stop in stale_turn_evidence::a_stop_and_every_other_control_hold_the_turn
    }

    pub fn a_message_and_the_stop_itself_are_no_other_control() {
        let plan = other_controls_plan(true, None);
        let without = other_controls_plan(false, None);
        let asking = other_controls_plan(false, Some(21));
        let beyond = other_controls_plan(false, Some(u64::MAX));
        proof { reveal_strlit("message"); reveal_strlit("interrupt"); }
        assert("message"@.len() == 7 && "interrupt"@.len() == 9);
        let ghost stop = StoredControl { status: QueriedText::One("queued"@), kind: QueriedText::One("interrupt"@), is_stop: true, target_turn: StoredCell::One(21), without_dispatch: true };
        assert(!control_is_selected(plan, stop) && control_is_selected(without, stop) && control_is_selected(plan, StoredControl { is_stop: false, ..stop }) && control_is_selected(plan, StoredControl { is_stop: false, kind: QueriedText::NoText, ..stop }) && !control_is_selected(plan, StoredControl { is_stop: false, kind: QueriedText::One("message"@), ..stop }) && control_is_selected(without, StoredControl { status: QueriedText::Many(set!["queued"@]), ..stop }) && !control_is_selected(without, StoredControl { kind: QueriedText::Many(set!["interrupt"@, "message"@]), ..stop }) && !control_is_selected(asking, stop) && control_is_selected(asking, StoredControl { target_turn: StoredCell::One(22), ..stop }) && control_is_selected(asking, StoredControl { without_dispatch: false, ..stop }) && control_is_selected(asking, StoredControl { kind: QueriedText::NoText, ..stop }) && control_is_selected(beyond, stop)); // checks other_controls_rule as stale-evidence-controls with stale_turn_evidence_client::a_message_and_the_stop_itself_are_no_other_control in stale_turn_evidence::a_stop_and_every_other_control_hold_the_turn
    }

    pub fn another_open_control_holds() {
        let held = other_control_hold(true);
        let free = other_control_hold(false);
        assert(held == Some(HoldReason::AgentControlPending) && free is None); // checks other_control_hold_rule as stale-evidence-other-control with stale_turn_evidence_client::another_open_control_holds in stale_turn_evidence::a_stop_and_every_other_control_hold_the_turn
    }

    fn observe_snapshot() {
        let reading = observe_turn(ObserveStep::Reading(true));
        let foreign = observe_turn(ObserveStep::Reading(false));
        let missing_command = observe_turn(ObserveStep::CommandRow(false));
        let command = observe_turn(ObserveStep::CommandRow(true));
        let candidate = TurnIdentity { command: "command", agent: "agent", turn: 3, generation: 2 };
        let response = ResponseEvidence {
            status: AgentResponseStatus::InProgress, command: "command", agent: "agent",
            kind: "send_message", dispatch: Some(candidate),
        };
        let open_response = observe_turn(ObserveStep::Response { candidate, evidence: response });
        let completed_response = observe_turn(ObserveStep::Response {
            candidate, evidence: ResponseEvidence { status: AgentResponseStatus::Completed, dispatch: None, ..response },
        });
        let undispatched_response = observe_turn(ObserveStep::Response {
            candidate, evidence: ResponseEvidence { dispatch: None, ..response },
        });
        let wrong_dispatch = observe_turn(ObserveStep::Response {
            candidate, evidence: ResponseEvidence {
                dispatch: Some(TurnIdentity { generation: 4, ..candidate }), ..response
            },
        });
        let approval_response = observe_turn(ObserveStep::Response {
            candidate, evidence: ResponseEvidence { status: AgentResponseStatus::WaitingAction, ..response },
        });
        let missing_agent = observe_turn(ObserveStep::AgentRow(false));
        let agent = observe_turn(ObserveStep::AgentRow(true));
        let agent_evidence = AgentEvidence {
            response: AgentResponseStatus::InProgress, delivery_allows_probe: true, active_turn: Some(3),
            generation: Some(2), owner_matches: true, status: AgentStatus::Working, operation_blocks: false,
        };
        let current = observe_turn(ObserveStep::Agent { turn: 3, generation: 2, evidence: agent_evidence });
        let unacknowledged = observe_turn(ObserveStep::Agent {
            turn: 3, generation: 2, evidence: AgentEvidence { delivery_allows_probe: false, active_turn: None, ..agent_evidence },
        });
        let changed = observe_turn(ObserveStep::Agent {
            turn: 3, generation: 2, evidence: AgentEvidence { owner_matches: false, ..agent_evidence },
        });
        let approval_agent = observe_turn(ObserveStep::Agent {
            turn: 3, generation: 2, evidence: AgentEvidence { status: AgentStatus::WaitingApproval, operation_blocks: true, ..agent_evidence },
        });
        let busy = observe_turn(ObserveStep::Agent {
            turn: 3, generation: 2, evidence: AgentEvidence { operation_blocks: true, ..agent_evidence },
        });
        let no_stop = observe_turn(ObserveStep::Stop { requested: false, seal: false, row: StopRow::Unread });
        let unsealed_stop = observe_turn(ObserveStep::Stop { requested: true, seal: false, row: StopRow::Missing });
        let read_stop = observe_turn(ObserveStep::Stop { requested: true, seal: true, row: StopRow::Unread });
        let missing_stop = observe_turn(ObserveStep::Stop { requested: true, seal: true, row: StopRow::Missing });
        let wrong_stop = observe_turn(ObserveStep::Stop {
            requested: true, seal: true, row: StopRow::Read { is_requested_stop: false },
        });
        let exact_stop = observe_turn(ObserveStep::Stop {
            requested: true, seal: true, row: StopRow::Read { is_requested_stop: true },
        });
        let pending = observe_turn(ObserveStep::OtherControls { found: true, conversation_present: false });
        let no_conversation = observe_turn(ObserveStep::OtherControls { found: false, conversation_present: false });
        let conversation = observe_turn(ObserveStep::OtherControls { found: false, conversation_present: true });
        let missing_parent = observe_turn(ObserveStep::ParentRow(false));
        let parent = observe_turn(ObserveStep::ParentRow(true));
        let parent_evidence = ParentEvidence {
            owner: "owner", agent_owner: "owner", status: SandboxStatus::Active, credential_pending: false,
            operation_in_flight: false, boot_known: true,
        };
        let ready_parent = observe_turn(ObserveStep::Parent(parent_evidence));
        let busy_parent = observe_turn(ObserveStep::Parent(ParentEvidence { credential_pending: true, boot_known: false, ..parent_evidence }));
        let unknown_boot = observe_turn(ObserveStep::Parent(ParentEvidence { boot_known: false, ..parent_evidence }));
        let checkpoint = CheckpointEvidence { matches_agent: true, assembling: true, sealed: true };
        let retained = observe_turn(ObserveStep::Checkpoint { retained: Some(checkpoint), terminal: true });
        let foreign_checkpoint = observe_turn(ObserveStep::Checkpoint {
            retained: Some(CheckpointEvidence { matches_agent: false, ..checkpoint }), terminal: true,
        });
        let assembling = observe_turn(ObserveStep::Checkpoint { retained: Some(checkpoint), terminal: false });
        let gap = observe_turn(ObserveStep::History(Err("history_unavailable")));
        let age = observe_turn(ObserveStep::History(Ok(900)));
        let quiet = observe_turn(ObserveStep::Quiet {
            age: 900, stop_requested: false, terminal: false, awaiting_input: true, operation: None, retained: None,
        });
        let progressing = observe_turn(ObserveStep::Quiet {
            age: 899, stop_requested: false, terminal: false, awaiting_input: true, operation: None, retained: None,
        });
        assert(reading is ReadCommand && foreign is InvalidReading); // checks observe_turn_rule with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read
        assert(missing_command matches ObserveAction::Hold(name) && name@ == "command_unavailable"@); // checks observe_turn_rule as observe_turn_missing_command with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(missing_agent matches ObserveAction::Hold(name) && name@ == "agent_unavailable"@); // checks observe_turn_rule as observe_turn_missing_agent with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(missing_parent matches ObserveAction::Hold(name) && name@ == "parent_unavailable"@); // checks observe_turn_rule as observe_turn_missing_parent with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(completed_response matches ObserveAction::Hold(name) && name@ == "canonical_result"@); // checks observe_turn_rule as observe_turn_completed_response with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(undispatched_response matches ObserveAction::Hold(name) && name@ == "delivery_uncertain"@); // checks observe_turn_rule as observe_turn_undispatched_response with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(wrong_dispatch matches ObserveAction::Hold(name) && name@ == "identity_changed"@); // checks observe_turn_rule as observe_turn_wrong_dispatch with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(approval_response matches ObserveAction::Hold(name) && name@ == "approval_pending"@); // checks observe_turn_rule as observe_turn_approval_response with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(unacknowledged matches ObserveAction::Hold(name) && name@ == "delivery_uncertain"@); // checks observe_turn_rule as observe_turn_unacknowledged with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(changed matches ObserveAction::Hold(name) && name@ == "identity_changed"@); // checks observe_turn_rule as observe_turn_changed with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(approval_agent matches ObserveAction::Hold(name) && name@ == "approval_pending"@); // checks observe_turn_rule as observe_turn_approval_agent with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(busy matches ObserveAction::Hold(name) && name@ == "agent_control_pending"@); // checks observe_turn_rule as observe_turn_busy with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(busy_parent matches ObserveAction::Hold(name) && name@ == "parent_control_pending"@); // checks observe_turn_rule as observe_turn_busy_parent with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(unknown_boot matches ObserveAction::Hold(name) && name@ == "runtime_identity_unavailable"@); // checks observe_turn_rule as observe_turn_unknown_boot with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(foreign_checkpoint matches ObserveAction::Hold(name) && name@ == "output_uncommitted"@); // checks observe_turn_rule as observe_turn_foreign_checkpoint with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(assembling matches ObserveAction::Hold(name) && name@ == "output_uncommitted"@); // checks observe_turn_rule as observe_turn_assembling with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(unsealed_stop matches ObserveAction::Hold(name) && name@ == "agent_control_pending"@); // checks observe_turn_rule as observe_turn_unsealed_stop with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(missing_stop matches ObserveAction::Hold(name) && name@ == "identity_changed"@); // checks observe_turn_rule as observe_turn_missing_stop with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(wrong_stop matches ObserveAction::Hold(name) && name@ == "agent_control_pending"@); // checks observe_turn_rule as observe_turn_wrong_stop with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(pending matches ObserveAction::Hold(name) && name@ == "agent_control_pending"@); // checks observe_turn_rule as observe_turn_pending with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(no_conversation matches ObserveAction::Hold(name) && name@ == "identity_changed"@); // checks observe_turn_rule as observe_turn_no_conversation with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(gap matches ObserveAction::Hold(name) && name@ == "history_unavailable"@); // checks observe_turn_rule as observe_turn_history_gap with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn
        assert(progressing is Progressing); // checks observe_turn_rule as observe_turn_still_progressing with stale_turn_evidence_client::observe_snapshot in stale_turn_settlement::an_observation_stops_before_the_next_snapshot_read definition of stale_turns::evidence::rules::observe_turn

        assert(command is DecodeCommand && open_response is ReadAgent && agent is DecodeAgent && current is CheckStop);
        assert(no_stop is ReadControls && read_stop is ReadStop && exact_stop is ReadControls && conversation is ReadParent);
        assert(parent is DecodeParent && ready_parent is ReadCheckpoint && retained is ReadHistory);
        assert(age matches ObserveAction::DecideQuiet(value) && value == 900);
        assert(quiet matches ObserveAction::Quiet { prewrite_only: false });
    }

}
