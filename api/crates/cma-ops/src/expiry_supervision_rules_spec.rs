verus! {

pub open spec fn expiry_supervision_timing_rule(timing: ExpiryTiming) -> bool {
    timing.tick_seconds == 5 && timing.drain_seconds == 3 && timing.burst_attempts == 20
}

pub open spec fn expiry_pending_work_rule(children: usize, work: ExpiryPendingWork) -> bool {
    work.join_child == (children > 0) && work.spawn_child == (children == 0)
        && if children == 0 { work.phase@ == "idle_scan"@ } else { work.phase@ == "reconciliation"@ }
}

pub open spec fn expiry_supervision_stop_rule(signal: Option<bool>, stop: bool) -> bool {
    stop == (signal != Some(false))
}

pub open spec fn expiry_metric_is(report: ExpiryReport, phase: &str, outcome: &str) -> bool {
    report.metric matches Some(metric) && metric.phase@ == phase@ && metric.outcome@ == outcome@
}

pub open spec fn expiry_warning_is(report: ExpiryReport, message: &str) -> bool {
    report.warning matches Some(warning) && warning@ == message@
}

pub open spec fn expiry_supervision_report_rule(observation: ExpiryObservation, report: ExpiryReport) -> bool {
    match observation {
        ExpiryObservation::Inventory(Ok(())) => {
            report.metric is None && report.warning is None && report.continue_burst
        }
        ExpiryObservation::Inventory(Err(())) => {
            expiry_metric_is(report, "orphan_inventory", "error")
                && expiry_warning_is(report, "home backup orphan discovery remains incomplete; durable deletions continue")
                && report.continue_burst
        }
        ExpiryObservation::Reconciliation(Ok(attempted)) => {
            report.warning is None && report.continue_burst == attempted
                && if attempted {
                    expiry_metric_is(report, "execution", "attempted")
                } else {
                    expiry_metric_is(report, "execution", "idle")
                }
        }
        ExpiryObservation::Reconciliation(Err(())) => {
            expiry_metric_is(report, "execution", "error")
                && expiry_warning_is(report, "home backup expiry will retry with durable authority")
                && !report.continue_burst
        }
    }
}

pub open spec fn expiry_child_warning_rule<Error>(
    joined: Option<Result<(), Error>>,
    warning: Option<&'static str>,
) -> bool {
    match warning {
        Some(message) => joined matches Some(Err(_))
            && message@ == "home backup expiry child terminated; durable authority is retained"@,
        None => !(joined matches Some(Err(_))),
    }
}

pub open spec fn expiry_stop_children_rule<Error>(drain: Result<(), Error>, abort: bool) -> bool {
    abort == (drain is Err)
}

}
