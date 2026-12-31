use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn reopen_hex(scalar: char) -> bool {
    ('0' <= scalar && scalar <= '9') || ('a' <= scalar && scalar <= 'f')
}

pub open spec fn reopen_digest_rule(digest: &str, valid: bool) -> bool {
    valid == (digest.spec_bytes().len() == 64
        && forall |i: int| 0 <= i < digest@.len() ==> reopen_hex(#[trigger] digest@[i]))
}

pub open spec fn reopen_work_rule(agent: ReopenAgent, authority: ReopenAuthority, held: bool) -> bool {
    held == match authority.restart {
        Some(restart) => {
            &&& agent.status is Restarting
            &&& agent.id@ == restart.agent@
            &&& restart.lease_held && restart.kind is RestartAgent && restart.phase is Executing
            &&& restart.operation@ == restart.lease_operation@
            &&& restart.open_operation@ == restart.lease_open_operation@
            &&& reopen_digest_rule(restart.request_sha256, true)
            &&& agent.generation is Some && agent.generation->0 + 1 == authority.generation
        },
        None => agent.status is Paused && !agent.leased,
    }
}

pub open spec fn reopen_agent_rule(agent: ReopenAgent, authority: ReopenAuthority, allowed: bool) -> bool {
    let unresolved = agent.delivery is Some && (agent.delivery->0 is DispatchFenced || agent.delivery->0 is RecoveryRequired);
    let idle = !agent.stop_requested && !unresolved && agent.active_turn is None;
    allowed == {
        &&& idle && reopen_work_rule(agent, authority, true)
        &&& agent.sandbox@ == authority.sandbox@ && agent.owner@ == authority.owner@
        &&& agent.operation_fence == authority.operation_fence
        &&& agent.conversation is Some && agent.conversation->0@ == authority.conversation@
        &&& agent.generation is Some && agent.generation->0 < authority.generation
    }
}

pub open spec fn reopen_generation_rule(parent: ReopenParent, lease: ReopenLease, target: Option<u64>) -> bool {
    let reserved = parent.status is Reviving && lease.kind is ReviveSandbox
        && parent.reservation is Some && parent.reservation->0.operation@ == lease.operation@;
    target == if parent.runtime_generation is Some {
        parent.runtime_generation
    } else if reserved {
        Some(parent.reservation->0.generation)
    } else {
        None
    }
}

pub open spec fn reopen_parent_rule(
    parent: ReopenParent, restart: Option<ReopenExpiry>, generation: u64, now_ms: i64, allowed: bool,
) -> bool {
    let by_restart = restart is Some && parent.status is Active
        && now_ms < restart->0.lease_until_ms && now_ms < restart->0.deadline_at_ms;
    let lease = parent.lease->0;
    let by_sandbox = restart is None && parent.lease is Some && lease.phase is Executing
        && now_ms < lease.lease_until_ms && now_ms < lease.deadline_at_ms
        && ((parent.status is Reviving && lease.kind is ReviveSandbox)
            || (parent.status is Rotating && lease.kind is UpdateSandboxImage))
        && reopen_generation_rule(parent, lease, Some(generation));
    allowed == (parent.unchanged && (by_restart || by_sandbox))
}

}
