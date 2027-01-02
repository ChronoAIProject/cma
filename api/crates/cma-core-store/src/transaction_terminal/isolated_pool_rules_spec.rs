verus! {

pub open spec fn epoch_record_rule<C, R>(
    epoch: u64, source: ClientSource<(C, R), C>, record: EpochRecord<C, R>,
) -> bool {
    &&& record.epoch == epoch && !record.retired
    &&& match source {
        ClientSource::Isolated((client, reaper)) =>
            record.client == client && record.owns_client && record.reaper == Some(reaper),
        ClientSource::Fallback(client) =>
            record.client == client && !record.owns_client && record.reaper is None,
    }
}

pub open spec fn epoch_build_source_rule<I, F>(
    source: &ClientSource<I, F>, epoch: u64, plan: ClientSource<(&I, u64), (&F, u64)>,
) -> bool {
    match source {
        ClientSource::Isolated(factory) =>
            plan matches ClientSource::Isolated((selected, id)) && selected == factory && id == epoch,
        ClientSource::Fallback(client) =>
            plan matches ClientSource::Fallback((selected, id)) && selected == client && id == epoch,
    }
}

pub open spec fn prebuild_epoch_rule(runtime_available: bool, epoch: Option<u64>) -> bool {
    match epoch {
        None => !runtime_available,
        Some(id) => runtime_available && id == 1,
    }
}

pub open spec fn initial_pool_state_rule<T>(prebuilt: Option<T>, state: PoolState<T>) -> bool {
    &&& state.current == prebuilt
    &&& state.next_epoch == if prebuilt is Some { 2u64 } else { 1u64 }
}

pub open spec fn isolated_checkout_rule<T>(
    current: Option<T>, next: u64, plan: Result<T, EpochRotation>,
) -> bool {
    match plan {
        Ok(epoch) => current == Some(epoch),
        Err(rotation) => {
            &&& current is None
            &&& rotation.replacement == next
            &&& rotation.next as int == if next == u64::MAX { next as int } else { next as int + 1 }
        },
    }
}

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

pub open spec fn isolated_source_rule<I, F>(source: &ClientSource<I, F>, isolated: bool) -> bool {
    isolated == (source is Isolated)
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

pub open spec fn retired_reaper_runtime_rule<R, E>(
    observed: Option<Result<R, E>>, action: ReaperRuntime<R, E>,
) -> bool {
    match observed {
        None => action is Idle,
        Some(Ok(runtime)) => action matches ReaperRuntime::Spawn(selected) && selected == runtime,
        Some(Err(error)) => action matches ReaperRuntime::DrainWithoutWorker(original) && original == error,
    }
}

pub open spec fn initial_factory_result_rule<T, E>(
    observed: Option<Result<T, E>>, initial: (Option<T>, Option<E>),
) -> bool {
    match observed {
        Some(Ok(epoch)) => initial == (Some(epoch), None),
        Some(Err(error)) => initial == (None, Some(error)),
        None => initial == (None, None),
    }
}

}
