use cma_conversation_domain::reopen_guard::{
    reopen_agent_allowed, reopen_agent_rule, reopen_digest_rule, reopen_generation, reopen_parent_allowed,
    reopen_work_held, reopen_work_rule, valid_reopen_digest, ReopenAgent, ReopenAuthority, ReopenDelivery, ReopenExpiry,
    ReopenLease, ReopenParent, ReopenReservation, ReopenRestart,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_reopen_digest(digest: &str, lowercase: &str)
    requires digest.spec_bytes().len() == 64, digest@.len() > 0, digest@[0] == 'A',
        lowercase.spec_bytes().len() == 64, forall |i: int| 0 <= i < lowercase@.len() ==> #[trigger] lowercase@[i] == 'a',
{
    let upper = valid_reopen_digest(digest);
    let accepted = valid_reopen_digest(lowercase);
    let empty = valid_reopen_digest("");
    proof {
        reveal_strlit("");
        assert("".spec_bytes().len() == 0);
    }
    assert(accepted && !upper && !empty); // checks reopen_digest_rule with reopen_guard_client::check_reopen_digest in reopen_guard::a_restart_reopens_only_with_its_exact_lease
}

pub fn check_reopen_work(digest: &str)
    requires reopen_digest_rule(digest, true),
{
    let agent = ReopenAgent {
        id: "agent", sandbox: "box", owner: "person", status: AgentStatus::Restarting, leased: true,
        operation_fence: 4, stop_requested: false, active_turn: None, delivery: None,
        conversation: Some("talk"), generation: Some(6),
    };
    let restart = ReopenRestart {
        agent: "agent", lease_held: true, kind: MajorOpKind::RestartAgent, phase: OpExecPhase::Executing,
        operation: "op", lease_operation: "op", open_operation: "open", lease_open_operation: "open",
        request_sha256: digest,
    };
    let authority = ReopenAuthority {
        sandbox: "box", owner: "person", operation_fence: 4, conversation: "talk", generation: 7, restart: Some(restart),
    };
    let held = reopen_work_held(agent, authority);
    let skipped = reopen_work_held(agent, ReopenAuthority { generation: 8, ..authority });
    let released = reopen_work_held(agent, ReopenAuthority { restart: Some(ReopenRestart { lease_held: false, ..restart }), ..authority });
    let paused = reopen_work_held(ReopenAgent { status: AgentStatus::Paused, leased: false, ..agent }, ReopenAuthority { restart: None, ..authority });
    let busy = reopen_work_held(ReopenAgent { status: AgentStatus::Paused, ..agent }, ReopenAuthority { restart: None, ..authority });
    assert(held && !skipped && !released && paused && !busy); // checks reopen_work_rule with reopen_guard_client::check_reopen_work in reopen_guard::a_restart_reopens_only_with_its_exact_lease
}

pub fn check_reopen_agent(agent: ReopenAgent<'_>, authority: ReopenAuthority<'_>)
    requires reopen_work_rule(agent, authority, true),
{
    let allowed = reopen_agent_allowed(agent, authority);
    let stopped = reopen_agent_allowed(ReopenAgent { stop_requested: true, ..agent }, authority);
    let fenced = reopen_agent_allowed(ReopenAgent { delivery: Some(ReopenDelivery::DispatchFenced), ..agent }, authority);
    let recovering = reopen_agent_allowed(ReopenAgent { delivery: Some(ReopenDelivery::RecoveryRequired), ..agent }, authority);
    let confirmed = reopen_agent_allowed(ReopenAgent { delivery: Some(ReopenDelivery::WriteConfirmed), ..agent }, authority);
    let settled = reopen_agent_allowed(ReopenAgent { delivery: Some(ReopenDelivery::RuntimeLost), ..agent }, authority);
    let quiet = reopen_agent_allowed(ReopenAgent { delivery: None, ..agent }, authority);
    let ghost exact = quiet == (agent.sandbox@ == authority.sandbox@ && agent.owner@ == authority.owner@
        && agent.operation_fence == authority.operation_fence && !agent.stop_requested && agent.active_turn is None
        && agent.conversation is Some && agent.conversation->0@ == authority.conversation@
        && agent.generation is Some && agent.generation->0 < authority.generation);
    let ghost blocked = agent.delivery == Some(ReopenDelivery::DispatchFenced) || agent.delivery == Some(ReopenDelivery::RecoveryRequired);
    assert(exact && !stopped && !fenced && !recovering && confirmed == quiet && settled == quiet && allowed == (quiet && !blocked)); // checks reopen_agent_rule with reopen_guard_client::check_reopen_agent in reopen_guard::a_paused_agent_reopens_with_its_own_conversation
}

pub fn check_reopen_generation(lease: ReopenLease<'_>)
    requires lease.kind is ReviveSandbox, lease.operation@ == "revive"@,
{
    let parent = ReopenParent {
        unchanged: true, status: SandboxStatus::Reviving, lease: Some(lease), runtime_generation: None,
        reservation: Some(ReopenReservation { operation: "revive", generation: 7 }),
    };
    proof {
        reveal_strlit("revive");
        reveal_strlit("other");
        assert("revive"@.len() != "other"@.len());
    }
    let reserved = reopen_generation(parent, lease);
    let foreign = reopen_generation(ReopenParent { reservation: Some(ReopenReservation { operation: "other", generation: 7 }), ..parent }, lease);
    let published = reopen_generation(ReopenParent { runtime_generation: Some(8), ..parent }, lease);
    let rotating = reopen_generation(ReopenParent { status: SandboxStatus::Rotating, ..parent }, lease);
    assert(reserved == Some(7u64) && foreign is None && published == Some(8u64) && rotating is None); // checks reopen_generation_rule with reopen_guard_client::check_reopen_generation in reopen_guard::a_revive_uses_only_its_own_reservation
}

pub fn check_reopen_parent(now_ms: i64)
    requires now_ms < 100,
{
    let lease = ReopenLease {
        operation: "revive", kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
        lease_until_ms: 100, deadline_at_ms: 200,
    };
    let parent = ReopenParent {
        unchanged: true, status: SandboxStatus::Reviving, lease: Some(lease), runtime_generation: Some(7), reservation: None,
    };
    let revive = reopen_parent_allowed(parent, None, 7, now_ms);
    let expired = reopen_parent_allowed(parent, None, 7, 100);
    let changed = reopen_parent_allowed(ReopenParent { unchanged: false, ..parent }, None, 7, now_ms);
    let other_generation = reopen_parent_allowed(parent, None, 8, now_ms);
    let active = ReopenParent { status: SandboxStatus::Active, ..parent };
    let without_restart = reopen_parent_allowed(active, None, 7, now_ms);
    let restart = reopen_parent_allowed(active, Some(ReopenExpiry { lease_until_ms: 100, deadline_at_ms: 200 }), 7, now_ms);
    let late = reopen_parent_allowed(active, Some(ReopenExpiry { lease_until_ms: 300, deadline_at_ms: now_ms }), 7, now_ms);
    assert(revive && !expired && !changed && !other_generation && !without_restart && restart && !late); // checks reopen_parent_rule with reopen_guard_client::check_reopen_parent in reopen_guard::the_sandbox_must_hold_a_live_reopen_lease
}

}
