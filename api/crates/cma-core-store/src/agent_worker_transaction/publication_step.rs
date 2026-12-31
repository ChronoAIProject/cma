//! Name the numbered step that one worker publication ends.
use layer2_core::sandbox::{lifecycle::MajorOpKind, store::AgentWorkMutation, Agent, Worktree};
use mongodb::bson::{doc, Document};

pub mod rules;
use rules::{
    binds_base, ends_step, needs_live_lease, stop_published, waits_again, BaseWrite, EndedStep,
    HeldStep, WaitedStep,
};

// formal: core — Compare the operation of the Agent with the fence and the holder of the publication. | Layer 2 Agent and mutation | Project the held lease and the last operation fence. | agent_worker_transaction::publication_step::rules::ends_step
pub fn numbered_publication(
    current: &Agent,
    mutation: &AgentWorkMutation,
    kind: MajorOpKind,
) -> bool {
    let held = current.operation_lease().map(|lease| HeldStep {
        kind: lease.op_kind,
        phase: lease.phase,
        fence: lease.op_fence,
        owner: &lease.owner_member,
    });
    let ended = EndedStep {
        kind,
        latest: current.operation_fence(),
        fence: mutation.fence,
        holder: &mutation.holder,
    };
    ends_step(held.as_ref(), &ended)
}

// formal: core — Name the publication that ends a numbered Stop. | Layer 2 Agent and mutation | Pass both statuses and the numbered step. | agent_worker_transaction::publication_step::rules::stop_published
pub fn publishes_stop(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let numbered = numbered_publication(current, mutation, MajorOpKind::StopAgent);
    stop_published(current.status, mutation.agent.status, numbered)
}

// formal: core — Name the publication that binds a startup to its Workspace. | Layer 2 Agent and mutation | Pass the stored base and the Worktree write. | agent_worker_transaction::publication_step::rules::binds_base
pub fn binds_workspace(current: &Agent, tree: &Worktree, mutation: &AgentWorkMutation) -> bool {
    let next = mutation.worktree.as_ref();
    let base = BaseWrite {
        stored_base: &tree.base_commit,
        stored_revision: tree.revision,
        next: next.map(|next| (next.expected_revision, next.worktree.base_commit.as_str())),
    };
    let starts = numbered_publication(current, mutation, MajorOpKind::StartAgent);
    binds_base(current.status, starts, &base)
}

/// An ordinary wait is due at once. A repeated wait after a confirmed abort may be delayed.
// formal: core — Name the publication of a startup that waits for its Workspace again. | Layer 2 Agent and mutation | Compare the two stored time texts. | agent_worker_transaction::publication_step::rules::waits_again
pub fn repeats_workspace_wait(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let step = WaitedStep {
        current: current.status,
        next: mutation.agent.status,
        starts: numbered_publication(current, mutation, MajorOpKind::StartAgent),
        untouched: current.has_no_runtime_effects(),
        logs: mutation.agent_logs.len(),
        writes_worktree: mutation.worktree.is_some(),
        writes_event: mutation.sandbox_event.is_some(),
    };
    let ready = &mutation.agent.work.ready_at;
    waits_again(&step, ready, &mutation.appended_at, |ready, appended| {
        ready >= appended
    })
}

// formal: core — Require a live work lease for a publication without a runtime effect. | BSON document and the server clock | Compare the stored end of the lease with the time of the server. | agent_worker_transaction::publication_step::rules::needs_live_lease
pub fn fence_publication_only_work_lease(
    filter: &mut Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
) {
    let starts = numbered_publication(current, mutation, MajorOpKind::StartAgent);
    let stops = publishes_stop(current, mutation);
    let untouched = current.has_no_runtime_effects();
    let same_receipts = current.work.receipts == mutation.agent.work.receipts;
    if needs_live_lease(starts, stops, untouched, same_receipts) {
        filter.insert(
            "$expr",
            doc! {
                "$gt": [
                    {"$dateFromString": {
                        "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                    }},
                    "$$NOW",
                ],
            },
        );
    }
}
