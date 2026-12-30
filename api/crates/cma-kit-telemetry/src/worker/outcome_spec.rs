verus! {
pub open spec fn phase_success_rule(outcome: &str) -> bool {
    outcome@ =~= "ok"@ || outcome@ =~= "idle"@ || outcome@ =~= "attempted"@
}

pub open spec fn completion_counter_rule(
    worker: &str, phase: &str, outcome: &str, observed: (Series<3>, u64),
) -> bool {
    let ((name, labels), amount) = observed;
    &&& name@ == "cma_worker_operations_total"@
    &&& amount == 1
    &&& labels@[0].0@ == "worker"@ && labels@[0].1@ == worker@
    &&& labels@[1].0@ == "phase"@ && labels@[1].1@ == phase@
    &&& labels@[2].0@ == "outcome"@ && labels@[2].1@ == outcome@
}

pub open spec fn completion_gauge_rule(
    worker: &str, phase: &str, outcome: &str, observed: Option<Series<2>>,
) -> bool {
    &&& observed.is_some() == phase_success_rule(outcome)
    &&& observed.is_some() ==> {
        let (name, labels) = observed->Some_0;
        &&& name@ == "cma_worker_phase_success_timestamp_seconds"@
        &&& labels@[0].0@ == "worker"@ && labels@[0].1@ == worker@
        &&& labels@[1].0@ == "phase"@ && labels@[1].1@ == phase@
    }
}
}
