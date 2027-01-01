verus! {

pub open spec fn holds_text(stored: Option<&str>, value: Seq<char>) -> bool {
    stored matches Some(text) && text@ == value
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

pub open spec fn hold_name_rule(reason: HoldReason, name: &str) -> bool {
    name@ == match reason {
        HoldReason::DeliveryUncertain => "delivery_uncertain"@,
        HoldReason::ApprovalPending => "approval_pending"@,
    }
}

pub open spec fn unconfirmed_turn_rule(for_terminal: bool, not_received: bool, turn: Option<u64>, looks_past: Option<u64>) -> bool {
    looks_past == if for_terminal && not_received { turn } else { None }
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

} // verus!
