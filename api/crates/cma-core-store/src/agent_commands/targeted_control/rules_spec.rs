verus! {
    pub open spec fn control_start_rule(bound: bool, start: ControlStart) -> bool {
        start == if bound { ControlStart::WriteFirst } else { ControlStart::ReadFirst }
    }

    pub open spec fn control_attempt_rule(end: ControlEnd, next: NextControl) -> bool {
        next == match end {
            ControlEnd::Driver { certainly_aborted } => if certainly_aborted { NextControl::Again } else { NextControl::Unavailable },
            ControlEnd::CommitAborted => NextControl::Again,
            ControlEnd::CommitUncertain => NextControl::Unavailable,
        }
    }

    pub open spec fn control_source_rule(mode: ControlMode, promotes: bool, promoted: bool, same: bool) -> bool {
        same <==> (mode == ControlMode::Reserve ==> promotes == promoted)
    }

    pub open spec fn missing_control_rule(mode: ControlMode, seen: ObservedRevision, step: MissingControl) -> bool {
        let output_advanced = seen.output_floor is Some && seen.output_floor->0 <= seen.expected < seen.current;
        step == match mode {
            ControlMode::Lookup => MissingControl::Missing { fenced: true },
            ControlMode::Reserve => MissingControl::Reserve { output_advanced },
            ControlMode::Inspect => if output_advanced {
                MissingControl::MissingAfterOutput { fenced: !seen.has_presentation }
            } else if seen.expected < seen.current {
                MissingControl::NeverAdmitted
            } else {
                MissingControl::Missing { fenced: !(seen.has_presentation && seen.expected == seen.current) }
            },
        }
    }

    pub open spec fn control_runtime_rule(stop: bool, sent_to: Option<u64>, running: Option<u64>, held: bool) -> bool {
        held <==> (stop ==> sent_to == running)
    }

    pub open spec fn time_precedes(earlier: &str, later: &str) -> bool {
        crate::agent_access_requests::collections::byte_order_matches(
            vstd::utf8::encode_utf8(earlier@), vstd::utf8::encode_utf8(later@), true)
    }

    pub open spec fn stop_deadline_rule(requested: &str, admitted: &str, limit: &str, deadline: StopDeadline) -> bool {
        deadline == if !time_precedes(admitted, requested) {
            StopDeadline::Passed
        } else if time_precedes(limit, requested) {
            StopDeadline::Limit
        } else {
            StopDeadline::Requested
        }
    }

    pub open spec fn live_stop_rule(stop: bool, expired: bool, live: bool) -> bool {
        live <==> (stop ==> !expired)
    }
}
