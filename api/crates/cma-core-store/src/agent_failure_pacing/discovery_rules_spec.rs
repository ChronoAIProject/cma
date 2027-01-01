use cma_sandbox_domain::placement::observed_scope_result;

verus! {

pub open spec fn startup_page_rule(
    limit: u16, maximum: u16, cursor_accepted: Option<bool>, result: bool,
) -> bool {
    result <==> 1 <= limit <= maximum && (cursor_accepted matches Some(accepted) ==> accepted)
}

// The scan holds the shard of the row's own Sandbox under its current placement. A UTC time ends in a literal Z.
pub open spec fn startup_row_rule(scope: &WorkScope, row: &StartupRow, result: bool) -> bool {
    result <==> {
        &&& row.id@.len() > 0 && row.ready_at@.len() > 0 && row.ready_at@.last() == 90
        &&& observed_scope_result(scope, scope.placement_revision, row.sandbox_shard, row.sandbox_shard, true)
        &&& row.ready_ms matches Some(ready_ms) && ready_ms >= 0
        &&& row.stored_shard matches Some(shard) && shard as int == row.sandbox_shard as int
    }
}

pub open spec fn discovery_index_rule(ordinary: bool, paced: bool, result: Option<WorkIndex>) -> bool {
    match result {
        Some(WorkIndex::Due) => ordinary,
        Some(WorkIndex::Paced) => paced && !ordinary,
        None => !ordinary && !paced,
    }
}

pub open spec fn marker_reads_rule(
    arm: Option<WorkIndex>, inspection_park: bool, ownership_hints: bool, reads: MarkerReads,
) -> bool {
    &&& reads.inspection_park <==> arm is Some && inspection_park
    &&& reads.ownership_hints <==> arm is Some && ownership_hints
}

pub open spec fn discovery_plan_rule(request: &DiscoveryRequest, plan: DiscoveryPlan) -> bool {
    &&& plan.arms == match (request.ordinary, request.paced) {
        (true, true) => DiscoveryArms::Union,
        (true, false) => DiscoveryArms::Due,
        (false, true) => DiscoveryArms::Paced,
        (false, false) => DiscoveryArms::Empty,
    }
    &&& plan.hints <==> request.hints && request.hints_enabled
    &&& plan.unclaimed_only <==> !request.include_claimed
}

pub open spec fn startup_page_plan_rule(request: &StartupPageRequest, plan: StartupPagePlan) -> bool {
    &&& plan.lease is ExpiredOrEnded <==> request.ended > 0
    &&& plan.custody is Unchecked <==> !request.owned
    &&& plan.custody is OtherLiveInstance <==> request.owned && request.ended > 0
    &&& plan.rows == request.limit as int + 1
}

// A replaced step has another operation, skill or message, so the refusal no longer holds it.
pub open spec fn cooldown_match_rule(step: &RefusedStep, held: CooldownMatch) -> bool {
    &&& held.operation is Exact <==> step.operation
    &&& held.operation is NotStarting <==> !step.operation && step.status is Starting
    &&& held.ready is Some <==> step.status is Ready
    &&& held.ready matches Some(ready) ==> {
        &&& ready.skill is Exact <==> step.skill
        &&& ready.first_message is Exact <==> step.first_message
    }
}

pub open spec fn owner_texts(owners: Seq<&str>) -> Seq<Seq<char>> {
    owners.map_values(|owner: &str| owner@)
}

pub open spec fn named_owners(owners: Seq<Option<&str>>) -> Seq<Seq<char>>
    decreases owners.len(),
{
    if owners.len() == 0 {
        Seq::empty()
    } else {
        let before = named_owners(owners.drop_last());
        match owners.last() {
            Some(owner) => if owner@.len() > 0 { before.push(owner@) } else { before },
            None => before,
        }
    }
}

pub open spec fn startup_owners_rule(owners: Seq<Option<&str>>, named: Option<Vec<&str>>) -> bool {
    match named {
        Some(named) => named@.len() > 0 && owner_texts(named@) == named_owners(owners),
        None => named_owners(owners).len() == 0,
    }
}

}
