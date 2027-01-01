//! The first adoption of an Agent log belongs to its original publication and live lease.
use layer2_core::sandbox::{store::AgentWorkMutation, Agent, AgentLogKind};

pub mod lineage;
pub mod prepared;
pub mod retirement;
pub mod rules;
pub mod selection;
pub mod staging;
use rules::{adoptable, published_events, Change, EventName, Publisher, WorkerLease};

/// Whether this publication may adopt the log of its Agent.
// formal: core — Report the opening of a starting Agent or the completed connection of a Restart. | Layer 2 Agent and publication | Borrow the lease, the worker and both states of the Agent. | agent_worker_transaction::pending_adoption::rules::adoptable
pub fn is_publication(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    adoptable(
        worker_lease(current),
        &publisher(mutation),
        &change(current, mutation),
    )
}

// formal: blocked — Name one log entry of a publication. | Layer 2 log event | An opened conversation has its own name, a change of the status keeps both statuses, and every other event has one common name. | pending_adoption::every_list_of_events_has_its_name
fn event_name(event: &AgentLogKind) -> EventName {
    match event {
        AgentLogKind::ConversationOpened { .. } => EventName::ConversationOpened,
        AgentLogKind::StatusChanged { from, to } => EventName::StatusChanged(*from, *to),
        _ => EventName::Other,
    }
}

// formal: blocked — Borrow the compared fields of the stored lease. | Layer 2 operation lease | The owner is borrowed and every other field is copied under its own name. | pending_adoption::a_start_continues_under_its_own_live_lease
fn worker_lease(agent: &Agent) -> Option<WorkerLease<'_>> {
    agent.operation_lease().map(|lease| WorkerLease {
        kind: lease.op_kind,
        phase: lease.phase,
        owner: &lease.owner_member,
        fence: lease.op_fence,
        until_ms: lease.lease_until_ms,
        deadline_ms: lease.deadline_at_ms,
    })
}

// formal: blocked — Borrow the worker and the fence of a publication. | Rust String borrow | The holder is borrowed and the fence is copied. | pending_adoption::a_start_continues_under_its_own_live_lease
fn publisher(mutation: &AgentWorkMutation) -> Publisher<'_> {
    Publisher {
        holder: &mutation.holder,
        fence: mutation.fence,
    }
}

// formal: core — Put the stored Agent beside the published one. | Layer 2 Agent and publication | Each pair holds the stored value first; Layer 2 compares the receipts. | agent_worker_transaction::pending_adoption::rules::published_events
fn change<'a>(current: &'a Agent, mutation: &'a AgentWorkMutation) -> Change<'a> {
    let next = &mutation.agent;
    let names: Vec<EventName> = mutation.agent_logs.iter().map(event_name).collect();
    Change {
        status: (current.status, next.status),
        conversation: (
            current.conversation.conversation_id.as_deref(),
            next.conversation.conversation_id.as_deref(),
        ),
        generation: (
            current.conversation.runtime_generation,
            next.conversation.runtime_generation,
        ),
        last_seq: (current.conversation.last_seq, next.conversation.last_seq),
        same_receipts: current.work.receipts == next.work.receipts,
        next_leased: next.operation_lease().is_some(),
        events: published_events(&names),
        worktree_changed: mutation.worktree.is_some(),
        sandbox_event: mutation.sandbox_event.is_some(),
    }
}
