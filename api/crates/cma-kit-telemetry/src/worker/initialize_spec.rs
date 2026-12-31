verus! {

pub open spec fn worker_initialization_rule(
    worker: &str, label: &str, metrics: Seq<InitialMetric>,
) -> bool {
    &&& label@ == worker@
    &&& metrics.len() == 7
    &&& metrics[0].0@ == "cma_worker_alive"@
    &&& metrics[1].0@ == "cma_worker_execution_available"@
    &&& metrics[2].0@ == "cma_worker_restarts_total"@
    &&& metrics[3].0@ == "cma_worker_heartbeat_timestamp_seconds"@
    &&& forall|i: int| 0 <= i < 7 ==> (((#[trigger] metrics[i]).1 is Counter) <==> i == 2)
    &&& forall|i: int| 0 <= i < 4 ==> (#[trigger] metrics[i]).2 is None
    &&& forall|i: int| 4 <= i < 7 ==> (
        (#[trigger] metrics[i]).0@ == "cma_worker_phase_success_timestamp_seconds"@
        && metrics[i].2 is Some
    )
    &&& metrics[4].2->Some_0@ == "discovery"@
    &&& metrics[5].2->Some_0@ == "execution"@
    &&& metrics[6].2->Some_0@ == "reconciliation"@
}

pub open spec fn initial_observation_rule(
    worker: &str, metric: InitialMetric, result: InitialObservation,
) -> bool {
    &&& result.name@ == metric.0@
    &&& result.worker.0@ == "worker"@
    &&& result.worker.1@ == worker@
    &&& (result.phase.is_none() <==> metric.2.is_none())
    &&& (result.phase matches Some((label, phase)) ==> {
        label@ == "phase"@ && phase@ == metric.2->Some_0@
    })
    &&& result.write == metric.1
    &&& result.value == 0
}

}
