verus! {

pub open spec fn phase_terminal(phase: AgentAccessPhase, result: bool) -> bool {
    result <==> phase is Succeeded || phase is Denied || phase is Failed
}

pub open spec fn phase_applying(phase: AgentAccessPhase, result: bool) -> bool {
    !result <==> phase is Pending || phase is Connecting || phase_terminal(phase, true)
}

pub open spec fn connection_services_visible(phase: AgentAccessPhase, visible: bool) -> bool {
    visible <==> !(phase is Pending || phase_terminal(phase, true))
}

pub open spec fn phase_status<T>(phase: AgentAccessPhase, statuses: [T; 6], result: T) -> bool {
    &&& (phase is Pending ==> result == statuses@[0])
    &&& (phase is Connecting ==> result == statuses@[1])
    &&& (phase_applying(phase, true) ==> result == statuses@[2])
    &&& (phase is Succeeded ==> result == statuses@[3])
    &&& (phase is Denied ==> result == statuses@[4])
    &&& (phase is Failed ==> result == statuses@[5])
}


pub open spec fn decision_fits_phase(
    phase: AgentAccessPhase, decision: DecisionKind, approval_time: bool, valid: bool,
) -> bool {
    valid <==> {
        &&& (decision is Approved <==> approval_time)
        &&& (phase is Pending ==> decision is None)
        &&& (phase is Denied ==> decision is Denied)
        &&& (!((phase is Pending) || (phase is Denied) || (phase is Failed))
            ==> decision is Approved)
    }
}

pub open spec fn evidence_fits_phase(
    phase: AgentAccessPhase, evidence: PhaseEvidence, valid: bool,
) -> bool {
    let crossed_pause = phase is Pausing || phase is Granting || phase is Reviving;
    let delivered = phase is Notifying || phase is Succeeded;
    valid <==> {
        &&& (crossed_pause && !evidence.hot_update ==> evidence.pause)
        &&& (delivered && !evidence.hot_update ==> evidence.pause && evidence.revive)
        &&& (phase is Updating || phase is Reviving || delivered ==> evidence.grant)
        &&& (delivered ==> evidence.credential && evidence.runtime)
        &&& (phase is Succeeded ==> evidence.notification)
    }
}


pub open spec fn delivered_generation_matches(
    stored: Option<u64>, legacy: Option<u64>, result: Option<u64>,
) -> bool {
    &&& (stored.is_some() ==> result == stored)
    &&& (stored.is_none() ==> result == legacy)
}


pub open spec fn notification_history_fits(
    attempt: u32, revision: u64, turn: Option<u64>, history: usize, valid: bool,
) -> bool {
    valid <==> {
        &&& 1 <= revision <= 9_223_372_036_854_775_807
        &&& (match turn {
            Some(sequence) => 1 <= sequence <= 9_223_372_036_854_775_807,
            None => true,
        })
        &&& history <= attempt <= 64
    }
}


pub open spec fn record_lease_fits(
    id: &str, phase: AgentAccessPhase, lease: Option<LeaseObservation>, valid: bool,
) -> bool {
    match lease {
        None => valid,
        Some(lease) => valid <==> {
            &&& !phase_terminal(phase, true)
            &&& lease.request_id@ == id@
            &&& 0 < lease.token@.len()
            &&& 0 < lease.holder@.len()
            &&& 0 < lease.expires_at
        },
    }
}

}
