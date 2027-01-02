verus! {

pub open spec fn turn_check_end_rule(result: Result<CheckEnd, &str>, action: CheckAction<'_>) -> bool {
    match result {
        Ok(end) => action == CheckAction::Clear(end),
        Err(reason) => action matches CheckAction::Report { reason: reported, end } && {
            reported@ == reason@
                && if reason@ == "observation_timeout"@ || reason@ == "terminal_investigation_timeout"@ {
                    end == CheckEnd::OutOfTime
                } else {
                    end == CheckEnd::Open
                }
        },
    }
}

pub open spec fn turn_investigation_rule(mode: CheckMode, observed_prewrite: bool, plan: InvestigationPlan) -> bool {
    &&& plan.for_terminal == (mode == CheckMode::Ask || mode == CheckMode::Stop)
    &&& plan.prewrite_only == (mode == CheckMode::Ask || observed_prewrite)
}

pub open spec fn turn_select_check_rule<P>(check: P, hold: Option<&str>, selection: (Option<P>, Option<&str>)) -> bool {
    match hold {
        Some(reason) => selection.0 is None
            && (selection.1 matches Some(reported) && reported@ == reason@),
        None => selection.0 == Some(check) && selection.1 is None,
    }
}

pub open spec fn turn_observation_action_rule<T>(
    purpose: ObservationUse,
    answer: TurnObservation<'_, T>,
    action: ObservationAction<'_, T>,
) -> bool {
    match answer {
        TurnObservation::Quiet(value) => action == ObservationAction::Continue(value),
        TurnObservation::Hold(reason) => action matches ObservationAction::Hold(held) && {
            if purpose == ObservationUse::ConfirmStop {
                held@ == "identity_changed"@
            } else {
                held@ == reason@
            }
        },
        TurnObservation::Progressing => match purpose {
            ObservationUse::Investigate => action is Open,
            ObservationUse::ConfirmStop =>
                action matches ObservationAction::Hold(held) && held@ == "identity_changed"@,
            ObservationUse::ConfirmSettlement =>
                action matches ObservationAction::Hold(held) && held@ == "progressing"@,
        },
    }
}

pub open spec fn turn_decline_action_rule(check: DeclineCheck, action: DeclineAction) -> bool {
    match check {
        DeclineCheck::Stream { stop_requested, has_stream } => {
            if !stop_requested && has_stream {
                action == DeclineAction::ReadClock
            } else {
                action == DeclineAction::Skip
            }
        },
        DeclineCheck::Assembly { may_ask_now, empty } => {
            if may_ask_now && (empty matches Some(value) && value) {
                action == DeclineAction::Ask
            } else {
                action == DeclineAction::Skip
            }
        },
    }
}

pub open spec fn turn_terminal_action_rule<T>(answer: TerminalAnswer<T>, action: TerminalAction<T>) -> bool {
    match answer {
        TerminalAnswer::Decline { prewrite_only, answer } => match answer {
            Some(Ok(value)) => action == (TerminalAction::UseProof { kind: ProofKind::Unwritten, value }),
            Some(Err(ProducerRefusal::CanonicalResult)) =>
                action matches TerminalAction::Hold(reason) && reason@ == "canonical_result"@,
            _ => {
                if !prewrite_only {
                    action is ReadSeal
                } else if answer == Some(Err(ProducerRefusal::Unsupported)) {
                    action matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unavailable"@
                } else {
                    action matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unconfirmed"@
                }
            },
        },
        TerminalAnswer::Seal { answer, empty } => match answer {
            Ok(value) => action == (TerminalAction::UseProof { kind: ProofKind::Stopped, value }),
            Err(ProducerRefusal::Unsupported) =>
                action matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unavailable"@,
            Err(ProducerRefusal::CanonicalResult) =>
                action matches TerminalAction::Hold(reason) && reason@ == "canonical_result"@,
            Err(ProducerRefusal::Unconfirmed) => {
                if empty matches Some(value) && !value {
                    action matches TerminalAction::Hold(reason) && reason@ == "output_uncommitted"@
                } else {
                    action is RefreshForStop
                }
            },
        },
        TerminalAnswer::Stop(answer) => action matches TerminalAction::Hold(reason) && {
            reason@ == match answer {
                Ok(()) => "producer_stop_pending"@,
                Err(ProducerRefusal::CanonicalResult) => "canonical_result"@,
                Err(ProducerRefusal::Unsupported | ProducerRefusal::Unconfirmed) =>
                    "producer_seal_unconfirmed"@,
            }
        },
    }
}

pub open spec fn turn_terminal_proof_rule(check: ProofCheck, valid: bool) -> bool {
    valid == match check {
        ProofCheck::Identity { kind, matches_unwritten, matches_admitted_stop, our_stop_key } => match kind {
            ProofKind::Unwritten => matches_unwritten && our_stop_key,
            ProofKind::Stopped => matches_admitted_stop,
        },
        ProofCheck::Size { bytes_read, encoded_bytes, limit } => {
            let largest = if bytes_read >= encoded_bytes { bytes_read } else { encoded_bytes };
            largest <= limit
        },
    }
}

pub open spec fn turn_terminal_fence_rule(check: TurnFence, passed: Result<(), &str>) -> bool {
    match check {
        TurnFence::Targets { same_turn, same_receipt } => {
            if same_turn && same_receipt {
                passed is Ok
            } else {
                passed matches Err(reason) && reason@ == "identity_changed"@
            }
        },
        TurnFence::SettlementTarget(same) => {
            if same {
                passed is Ok
            } else {
                passed matches Err(reason) && reason@ == "identity_changed"@
            }
        },
        TurnFence::StopKey(same) => {
            if same {
                passed is Ok
            } else {
                passed matches Err(reason) && reason@ == "identity_changed"@
            }
        },
        TurnFence::Recorder(recording) => {
            if recording {
                passed is Ok
            } else {
                passed matches Err(reason) && reason@ == "recorder_unavailable"@
            }
        },
    }
}

pub open spec fn turn_settlement_hold_rule(conflict: bool, reason: &str) -> bool {
    reason@ == if conflict { "terminal_conflict"@ } else { "terminal_unconfirmed"@ }
}

} // verus!
