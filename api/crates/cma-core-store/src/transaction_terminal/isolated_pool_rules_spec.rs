verus! {

pub open spec fn retired_client_handoff_rule(
    owned_retired: Option<bool>, has_reaper: bool, send: bool,
) -> bool {
    send <==> owned_retired == Some(true) && has_reaper
}

pub open spec fn retired_queue_rule(
    queued: usize, worker_running: bool, plan: RetiredQueuePlan,
) -> bool {
    &&& (plan.evict_oldest <==> 128 <= queued)
    &&& (plan.start_worker <==> !worker_running)
}

pub open spec fn epoch_ownership_rule(owned: bool, action: RetirementAccess) -> bool {
    (action is MarkOwned) == owned
}

pub open spec fn isolated_epoch_rotation_rule(
    active: Option<u64>, failed: u64, next: u64, result: Option<EpochRotation>,
) -> bool {
    &&& (result is None) == (active != Some(failed))
    &&& match result {
        None => true,
        Some(plan) => {
            &&& plan.replacement == next
            &&& plan.next as int == if next == u64::MAX { next as int } else { next as int + 1 }
        },
    }
}

}
