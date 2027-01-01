//! The rows of one activity observation, taken as a whole.
use super::order::{activity_ids_ordered, activity_row_count_allowed};
use super::vector_rules::{
    activity_agent_member, activity_log_matches, activity_rows_match, activity_sandbox_row_matches,
    valid_activity_row_metadata, ActivityCounterValues, ActivityRowObservation,
    RuntimeActivityCounter,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rows_spec.rs");

/// The borrowed rows of a Sandbox, one list for each collection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityVectorRows<'a> {
    pub sandbox_id: &'a str,
    pub sandbox: ActivityRowObservation<'a>,
    pub workspaces: Vec<ActivityRowObservation<'a>>,
    pub agents: Vec<ActivityRowObservation<'a>>,
    pub command_orders: Vec<ActivityRowObservation<'a>>,
    pub commands: Vec<ActivityRowObservation<'a>>,
    pub log_heads: Vec<ActivityRowObservation<'a>>,
    pub log_tails: Vec<ActivityRowObservation<'a>>,
    pub desktop_leases: Vec<ActivityRowObservation<'a>>,
}

/// The log rows of one Agent in one collection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentLogRows {
    Absent,
    Single(Option<u64>),
    Repeated,
}

// Rule — Each counter keeps its own slot. A counter that was not observed has none.
#[cfg_attr(verus_keep_ghost, verus_spec(slots => ensures counter_slots_rule(observed@, slots@)))]
pub fn counter_slots(observed: &[(RuntimeActivityCounter, Option<u64>)]) -> ActivityCounterValues {
    let mut slots: ActivityCounterValues = [None; 11];
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= observed@.len(),
            forall|slot: int| 0 <= slot < 11 ==> #[trigger] slots@[slot] == counter_slot(observed@, next as int, slot),
        decreases observed@.len() - next,
    ))]
    while next < observed.len() {
        let (counter, value) = observed[next];
        slots[counter.index()] = Some(value);
        next += 1;
    }
    slots
}

// Rule — A collection has at most 512 valid rows, each identifier after the one before it in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures activity_group_rule(rows@, valid)))]
pub fn activity_group_valid(rows: &[ActivityRowObservation<'_>]) -> bool {
    if !activity_row_count_allowed(rows.len()) {
        return false;
    }
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(),
            forall|i: int| 0 <= i < next ==> recorded_row(#[trigger] rows@[i]),
            forall|i: int| 1 <= i < next ==> #[trigger] ascending_row(rows@, i),
        decreases rows@.len() - next,
    ))]
    while next < rows.len() {
        let row = &rows[next];
        if !valid_activity_row_metadata(row.id, row.revision, row.metadata_sha256) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!recorded_row(rows@[next as int])); }
            return false;
        }
        if next > 0 && !activity_ids_ordered(rows[next - 1].id.as_bytes(), row.id.as_bytes()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!ascending_row(rows@, next as int)); }
            return false;
        }
        next += 1;
    }
    true
}

// Rule — Every row names an Agent of the same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(known => ensures activity_agents_known_rule(agents@, rows@, known)))]
pub fn activity_agents_known(
    agents: &[ActivityRowObservation<'_>],
    rows: &[ActivityRowObservation<'_>],
) -> bool {
    let mut names: Vec<&str> = Vec::with_capacity(agents.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= agents@.len(),
            names@.len() == index,
            forall|i: int| 0 <= i < index ==> (#[trigger] names@[i])@ == agents@[i].id@,
        decreases agents@.len() - index,
    ))]
    while index < agents.len() {
        names.push(agents[index].id);
        index += 1;
    }
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(),
            names@.len() == agents@.len(),
            forall|i: int| 0 <= i < names@.len() ==> (#[trigger] names@[i])@ == agents@[i].id@,
            forall|i: int| 0 <= i < next ==> listed_agent(agents@, (#[trigger] rows@[i]).id@),
        decreases rows@.len() - next,
    ))]
    while next < rows.len() {
        let member = activity_agent_member(names.as_slice(), rows[next].id);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let name = rows@[next as int].id@;
            if member {
                let i = choose|i: int| 0 <= i < names@.len() && (#[trigger] names@[i])@ == name;
                assert(agents@[i].id@ == name);
            } else if listed_agent(agents@, name) {
                let i = choose|i: int| 0 <= i < agents@.len() && (#[trigger] agents@[i]).id@ == name;
                assert(names@[i]@ == name);
            }
            assert(member == listed_agent(agents@, name));
        }
        if !member {
            return false;
        }
        next += 1;
    }
    true
}

// Rule — An Agent has no row, one row with this sequence, or repeated rows in a log collection.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures single_log_row_rule(rows@, agent@, found)))]
pub fn single_log_row(rows: &[ActivityRowObservation<'_>], agent: &str) -> AgentLogRows {
    let mut found: Option<usize> = None;
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(),
            match found {
                None => forall|i: int| 0 <= i < next ==> (#[trigger] rows@[i]).id@ != agent@,
                Some(at) => at < next && rows@[at as int].id@ == agent@
                    && forall|i: int| 0 <= i < next && i != at ==> (#[trigger] rows@[i]).id@ != agent@,
            },
        decreases rows@.len() - next,
    ))]
    while next < rows.len() {
        if rows[next].id == agent {
            if found.is_some() {
                return AgentLogRows::Repeated;
            }
            found = Some(next);
        }
        next += 1;
    }
    match found {
        None => AgentLogRows::Absent,
        Some(at) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(only_log_row(rows@, agent@, at as int)); }
            AgentLogRows::Single(rows[at].last_seq)
        }
    }
}

// Rule — The log of an Agent ends at the sequence of the Agent, in exactly one head or tail. An empty log needs no row.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures agent_log_covered_rule(*agent, heads@, tails@, covered)))]
pub fn agent_log_covered(
    agent: &ActivityRowObservation<'_>,
    heads: &[ActivityRowObservation<'_>],
    tails: &[ActivityRowObservation<'_>],
) -> bool {
    let head = single_log_row(heads, agent.id);
    let tail = single_log_row(tails, agent.id);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let rows = heads@ + tails@;
        let name = agent.id@;
        assert forall|i: int| 0 <= i < heads@.len() implies #[trigger] rows[i] == heads@[i] by {}
        assert forall|i: int| 0 <= i < tails@.len() implies rows[heads@.len() + i] == #[trigger] tails@[i] by {}
        assert forall|i: int| heads@.len() <= i < rows.len() implies #[trigger] rows[i] == tails@[i - heads@.len()] by {}
        if let AgentLogRows::Single(sequence) = head {
            let i = choose|i: int| #[trigger] only_log_row(heads@, name, i) && heads@[i].last_seq == sequence;
            assert(rows[i].id@ == name);
            if tail is Absent {
                assert(only_log_row(rows, name, i));
            }
        }
        if let AgentLogRows::Single(sequence) = tail {
            let i = choose|i: int| #[trigger] only_log_row(tails@, name, i) && tails@[i].last_seq == sequence;
            assert(rows[heads@.len() + i].id@ == name);
            if head is Absent {
                assert(only_log_row(rows, name, heads@.len() + i));
            }
        }
        if head is Repeated {
            let (i, j) = choose|i: int, j: int| 0 <= i < j < heads@.len()
                && (#[trigger] heads@[i]).id@ == name && (#[trigger] heads@[j]).id@ == name;
            assert(rows[i].id@ == name && rows[j].id@ == name);
        }
        if tail is Repeated {
            let (i, j) = choose|i: int, j: int| 0 <= i < j < tails@.len()
                && (#[trigger] tails@[i]).id@ == name && (#[trigger] tails@[j]).id@ == name;
            assert(rows[heads@.len() + i].id@ == name && rows[heads@.len() + j].id@ == name);
        }
    }
    let (count, first) = match (head, tail) {
        (AgentLogRows::Absent, AgentLogRows::Absent) => (0, None),
        (AgentLogRows::Single(sequence), AgentLogRows::Absent)
        | (AgentLogRows::Absent, AgentLogRows::Single(sequence)) => (1, Some(sequence)),
        _ => return false,
    };
    activity_log_matches(agent.revision, agent.last_seq, count, first)
}

// Rule — The rows describe one complete Sandbox: its own row, seven valid collections, lanes and logs of known Agents, and the whole log of every Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures activity_vector_rule(*vector, valid)))]
pub fn activity_vector_valid(vector: &ActivityVectorRows<'_>) -> bool {
    let own = &vector.sandbox;
    let agents = vector.agents.as_slice();
    let heads = vector.log_heads.as_slice();
    let tails = vector.log_tails.as_slice();
    if !valid_activity_row_metadata(own.id, own.revision, own.metadata_sha256)
        || !activity_sandbox_row_matches(vector.sandbox_id, own.id, own.revision, own.last_seq)
        || !activity_group_valid(vector.workspaces.as_slice())
        || !activity_group_valid(agents)
        || !activity_group_valid(vector.command_orders.as_slice())
        || !activity_group_valid(vector.commands.as_slice())
        || !activity_group_valid(heads)
        || !activity_group_valid(tails)
        || !activity_group_valid(vector.desktop_leases.as_slice())
        || !activity_agents_known(agents, vector.command_orders.as_slice())
        || !activity_agents_known(agents, heads)
        || !activity_agents_known(agents, tails)
    {
        return false;
    }
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= agents@.len(),
            agents@ == vector.agents@,
            heads@ == vector.log_heads@,
            tails@ == vector.log_tails@,
            forall|i: int| 0 <= i < next ==> agent_log_covered_rule(#[trigger] agents@[i], heads@, tails@, true),
        decreases agents@.len() - next,
    ))]
    while next < agents.len() {
        if !agent_log_covered(&agents[next], heads, tails) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!agent_log_covered_rule(vector.agents@[next as int], heads@, tails@, true));
            }
            return false;
        }
        next += 1;
    }
    true
}

// Rule — A collection shows activity when one of its rows does.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures activity_rows_active_rule(rows@, active)))]
pub fn activity_rows_active(rows: &[ActivityRowObservation<'_>]) -> bool {
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(),
            forall|i: int| 0 <= i < next ==> !(#[trigger] rows@[i]).active,
        decreases rows@.len() - next,
    ))]
    while next < rows.len() {
        if rows[next].active {
            return true;
        }
        next += 1;
    }
    false
}

// Rule — A Sandbox shows activity when its own row or a row of any collection does.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures activity_vector_active_rule(*vector, active)))]
pub fn activity_vector_active(vector: &ActivityVectorRows<'_>) -> bool {
    vector.sandbox.active
        || activity_rows_active(vector.workspaces.as_slice())
        || activity_rows_active(vector.agents.as_slice())
        || activity_rows_active(vector.command_orders.as_slice())
        || activity_rows_active(vector.commands.as_slice())
        || activity_rows_active(vector.log_heads.as_slice())
        || activity_rows_active(vector.log_tails.as_slice())
        || activity_rows_active(vector.desktop_leases.as_slice())
}

// Rule — Two collections are the same when they have the same rows in the same order.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures activity_groups_match_rule(left@, right@, same)))]
pub fn activity_groups_match(
    left: &[ActivityRowObservation<'_>],
    right: &[ActivityRowObservation<'_>],
) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= left@.len(),
            left@.len() == right@.len(),
            forall|i: int| 0 <= i < next ==> #[trigger] same_row(left@, right@, i),
        decreases left@.len() - next,
    ))]
    while next < left.len() {
        if !activity_rows_match(&left[next], &right[next]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!same_row(left@, right@, next as int)); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(same_row(left@, right@, next as int)); }
        next += 1;
    }
    true
}

// Rule — Two observations show the same Sandbox when its own row and all seven collections are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures activity_vectors_match_rule(*left, *right, same)))]
pub fn activity_vectors_match(
    left: &ActivityVectorRows<'_>,
    right: &ActivityVectorRows<'_>,
) -> bool {
    left.sandbox_id == right.sandbox_id
        && activity_rows_match(&left.sandbox, &right.sandbox)
        && activity_groups_match(left.workspaces.as_slice(), right.workspaces.as_slice())
        && activity_groups_match(left.agents.as_slice(), right.agents.as_slice())
        && activity_groups_match(
            left.command_orders.as_slice(),
            right.command_orders.as_slice(),
        )
        && activity_groups_match(left.commands.as_slice(), right.commands.as_slice())
        && activity_groups_match(left.log_heads.as_slice(), right.log_heads.as_slice())
        && activity_groups_match(left.log_tails.as_slice(), right.log_tails.as_slice())
        && activity_groups_match(
            left.desktop_leases.as_slice(),
            right.desktop_leases.as_slice(),
        )
}
