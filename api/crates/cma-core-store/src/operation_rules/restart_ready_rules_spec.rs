verus! {

pub open spec fn restart_settle_step_rule<R, W, H>(
    facts: &ReadyFacts<'_, R, W, H>, step: ReadyStep<'_, R, W, H>,
) -> bool {
    let live = facts.fence == Some(ReadyFence::Current);
    let running = live && facts.running matches Some(Some(_));
    let prepared = running && facts.prepared is Some;
    let matched = prepared && facts.matched == Some(true);
    let recorded = matched && facts.history matches Some(Some(_));
    let fenced = recorded && facts.effect_fenced && facts.lineage_fenced;
    let written = fenced && facts.settled == Some(ReadyFence::Current);
    &&& (step is CheckFence <==> facts.fence is None)
    &&& (step is Stale <==> facts.fence == Some(ReadyFence::Stale)
        || fenced && facts.settled == Some(ReadyFence::Stale))
    &&& (step is Superseded <==> facts.fence == Some(ReadyFence::Superseded)
        || live && facts.running == Some(None)
        || prepared && facts.matched == Some(false)
        || fenced && facts.settled == Some(ReadyFence::Superseded))
    &&& (step is ReadRunning <==> live && facts.running is None)
    &&& (step is Prepare <==> running && facts.prepared is None)
    &&& (step is MatchRow <==> prepared && facts.matched is None)
    &&& (step is Record <==> matched && facts.history is None)
    &&& (step is SequenceConflict <==> matched && facts.history == Some(None))
    &&& (step is FenceEffect <==> recorded && !facts.effect_fenced)
    &&& (step is FenceLineage <==> recorded && facts.effect_fenced && !facts.lineage_fenced)
    &&& (step is Settle <==> fenced && facts.settled is None)
    &&& (step is AppendEvent <==> written && !facts.event_written)
    &&& (step is Published <==> written && facts.event_written)
    &&& (step matches ReadyStep::Prepare(value) ==> facts.running == Some(Some(value)))
    &&& (step matches ReadyStep::MatchRow(value) ==> facts.prepared == Some(value))
    &&& (step matches ReadyStep::Record(value) ==> facts.prepared == Some(value))
    &&& (step matches ReadyStep::Settle(value) ==> facts.prepared == Some(value))
    &&& (step matches ReadyStep::Published(value, history) ==>
        facts.prepared == Some(value) && facts.history == Some(Some(history)))
}

pub open spec fn restart_running_step_rule(
    source: bool, idle: bool, continues: bool, lease: Option<ReadyLease>, step: RunningStep,
) -> bool {
    let current = source && idle && continues;
    let qualified = lease matches Some(held) && held.renewed && held.held <= held.fence
        && ((held.updated, held.published) matches (Some(previous), Some(at)) && previous <= at);
    &&& (step is Superseded <==> !current)
    &&& (step is ReadLease <==> current && lease is None)
    &&& (step is Conflict <==> current && lease is Some && !qualified)
    &&& (step is Running <==> current && qualified)
}

pub open spec fn restart_ready_plan_rule(
    transitioned: bool, last: u64, incarnation: u64, fence: u64, plan: ReadyPlan,
) -> bool {
    &&& (plan is Conflict <==> !transitioned)
    &&& (plan is SequenceConflict <==> transitioned && last as int + 2 > u64::MAX as int)
    &&& (plan matches ReadyPlan::Publish {
        opened, ready, incarnation: generation, fence: writer, clear_debt
    } ==> opened as int == last as int + 1 && ready as int == last as int + 2
        && generation == incarnation && writer == fence && clear_debt)
}

pub open spec fn restart_ready_readback_rule<T>(
    witness: ReadyWitness<'_, T>, found: Option<bool>, history_verified: bool, step: ReadyReadback<'_, T>,
) -> bool {
    &&& (step is Read <==> found is None)
    &&& (step is Unconfirmed <==> found == Some(false))
    &&& (step is VerifyHistory <==> found == Some(true) && !history_verified)
    &&& (step is Applied <==> found == Some(true) && history_verified)
    &&& (step matches ReadyReadback::Read { agent, status, operation, finality, attachment, dispatch } ==>
        agent@ == witness.agent@ && status@ == "ready"@
        && operation == witness.operation && finality == witness.finality
        && attachment == witness.attachment && dispatch == witness.dispatch)
}

}
