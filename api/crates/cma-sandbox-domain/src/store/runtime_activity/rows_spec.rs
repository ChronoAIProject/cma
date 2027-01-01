use super::order::strict_byte_order;
use super::vector_rules::{activity_counter_index_rule, activity_row_equality_rule, activity_row_metadata_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn counter_slot(
    observed: Seq<(RuntimeActivityCounter, Option<u64>)>, count: int, slot: int,
) -> Option<Option<u64>>
    decreases count,
{
    if count <= 0 {
        None
    } else if activity_counter_index_rule(observed[count - 1].0, slot as usize) {
        Some(observed[count - 1].1)
    } else {
        counter_slot(observed, count - 1, slot)
    }
}

pub open spec fn counter_slots_rule(
    observed: Seq<(RuntimeActivityCounter, Option<u64>)>, slots: Seq<Option<Option<u64>>>,
) -> bool {
    &&& slots.len() == 11
    &&& forall|slot: int| 0 <= slot < 11
        ==> #[trigger] slots[slot] == counter_slot(observed, observed.len() as int, slot)
}

pub open spec fn recorded_row(row: ActivityRowObservation<'_>) -> bool {
    activity_row_metadata_rule(row.id, row.revision, row.metadata_sha256, true)
}

pub open spec fn ascending_row(rows: Seq<ActivityRowObservation<'_>>, index: int) -> bool {
    strict_byte_order(rows[index - 1].id.spec_bytes(), rows[index].id.spec_bytes())
}

pub open spec fn activity_group_rule(rows: Seq<ActivityRowObservation<'_>>, valid: bool) -> bool {
    valid == (rows.len() <= 512
        && (forall|i: int| 0 <= i < rows.len() ==> recorded_row(#[trigger] rows[i]))
        && (forall|i: int| 1 <= i < rows.len() ==> #[trigger] ascending_row(rows, i)))
}

pub open spec fn listed_agent(agents: Seq<ActivityRowObservation<'_>>, name: Seq<char>) -> bool {
    exists|i: int| 0 <= i < agents.len() && (#[trigger] agents[i]).id@ == name
}

pub open spec fn activity_agents_known_rule(
    agents: Seq<ActivityRowObservation<'_>>, rows: Seq<ActivityRowObservation<'_>>, known: bool,
) -> bool {
    known == forall|i: int| 0 <= i < rows.len() ==> listed_agent(agents, (#[trigger] rows[i]).id@)
}

pub open spec fn no_log_row(rows: Seq<ActivityRowObservation<'_>>, agent: Seq<char>) -> bool {
    forall|i: int| 0 <= i < rows.len() ==> (#[trigger] rows[i]).id@ != agent
}

pub open spec fn only_log_row(rows: Seq<ActivityRowObservation<'_>>, agent: Seq<char>, at: int) -> bool {
    &&& 0 <= at < rows.len() && rows[at].id@ == agent
    &&& forall|i: int| 0 <= i < rows.len() && i != at ==> (#[trigger] rows[i]).id@ != agent
}

pub open spec fn single_log_row_rule(
    rows: Seq<ActivityRowObservation<'_>>, agent: Seq<char>, found: AgentLogRows,
) -> bool {
    match found {
        AgentLogRows::Absent => no_log_row(rows, agent),
        AgentLogRows::Single(sequence) =>
            exists|i: int| #[trigger] only_log_row(rows, agent, i) && rows[i].last_seq == sequence,
        AgentLogRows::Repeated => exists|i: int, j: int| 0 <= i < j < rows.len()
            && (#[trigger] rows[i]).id@ == agent && (#[trigger] rows[j]).id@ == agent,
    }
}

pub open spec fn agent_log_covered_rule(
    agent: ActivityRowObservation<'_>, heads: Seq<ActivityRowObservation<'_>>,
    tails: Seq<ActivityRowObservation<'_>>, covered: bool,
) -> bool {
    let rows = heads + tails;
    let empty = agent.last_seq == Some(0u64) && no_log_row(rows, agent.id@);
    let ends = exists|i: int| #[trigger] only_log_row(rows, agent.id@, i) && rows[i].last_seq == agent.last_seq;
    covered == (agent.revision is Some && agent.last_seq is Some && (empty || ends))
}

pub open spec fn whole_vector(vector: ActivityVectorRows<'_>) -> bool {
    let own = recorded_row(vector.sandbox) && vector.sandbox.id@ == vector.sandbox_id@
        && vector.sandbox.revision is Some && vector.sandbox.last_seq is Some;
    let groups = activity_group_rule(vector.workspaces@, true) && activity_group_rule(vector.agents@, true)
        && activity_group_rule(vector.command_orders@, true) && activity_group_rule(vector.commands@, true)
        && activity_group_rule(vector.log_heads@, true) && activity_group_rule(vector.log_tails@, true)
        && activity_group_rule(vector.desktop_leases@, true);
    let lanes = activity_agents_known_rule(vector.agents@, vector.command_orders@, true)
        && activity_agents_known_rule(vector.agents@, vector.log_heads@, true)
        && activity_agents_known_rule(vector.agents@, vector.log_tails@, true);
    let logs = forall|i: int| 0 <= i < vector.agents@.len()
        ==> agent_log_covered_rule(#[trigger] vector.agents@[i], vector.log_heads@, vector.log_tails@, true);
    own && groups && lanes && logs
}

pub open spec fn activity_vector_rule(vector: ActivityVectorRows<'_>, valid: bool) -> bool {
    valid == whole_vector(vector)
}

pub open spec fn activity_rows_active_rule(rows: Seq<ActivityRowObservation<'_>>, active: bool) -> bool {
    active == exists|i: int| 0 <= i < rows.len() && (#[trigger] rows[i]).active
}

pub open spec fn idle_vector(vector: ActivityVectorRows<'_>) -> bool {
    !vector.sandbox.active
        && activity_rows_active_rule(vector.workspaces@, false) && activity_rows_active_rule(vector.agents@, false)
        && activity_rows_active_rule(vector.command_orders@, false) && activity_rows_active_rule(vector.commands@, false)
        && activity_rows_active_rule(vector.log_heads@, false) && activity_rows_active_rule(vector.log_tails@, false)
        && activity_rows_active_rule(vector.desktop_leases@, false)
}

pub open spec fn activity_vector_active_rule(vector: ActivityVectorRows<'_>, active: bool) -> bool {
    active == !idle_vector(vector)
}

pub open spec fn same_row(
    left: Seq<ActivityRowObservation<'_>>, right: Seq<ActivityRowObservation<'_>>, index: int,
) -> bool {
    activity_row_equality_rule(&left[index], &right[index], true)
}

pub open spec fn activity_groups_match_rule(
    left: Seq<ActivityRowObservation<'_>>, right: Seq<ActivityRowObservation<'_>>, same: bool,
) -> bool {
    same == (left.len() == right.len()
        && forall|i: int| 0 <= i < left.len() ==> #[trigger] same_row(left, right, i))
}

pub open spec fn same_vector(left: ActivityVectorRows<'_>, right: ActivityVectorRows<'_>) -> bool {
    let own = left.sandbox_id@ == right.sandbox_id@
        && activity_row_equality_rule(&left.sandbox, &right.sandbox, true);
    let first = activity_groups_match_rule(left.workspaces@, right.workspaces@, true)
        && activity_groups_match_rule(left.agents@, right.agents@, true)
        && activity_groups_match_rule(left.command_orders@, right.command_orders@, true)
        && activity_groups_match_rule(left.commands@, right.commands@, true);
    let last = activity_groups_match_rule(left.log_heads@, right.log_heads@, true)
        && activity_groups_match_rule(left.log_tails@, right.log_tails@, true)
        && activity_groups_match_rule(left.desktop_leases@, right.desktop_leases@, true);
    own && first && last
}

pub open spec fn activity_vectors_match_rule(
    left: ActivityVectorRows<'_>, right: ActivityVectorRows<'_>, same: bool,
) -> bool {
    same == same_vector(left, right)
}

} // verus!
