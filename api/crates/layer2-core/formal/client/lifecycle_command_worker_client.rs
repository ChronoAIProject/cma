mod lifecycle_command_worker_cases {
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use layer2_core::sandbox::store::lifecycle_command_worker::*;
use vstd::prelude::*;

verus! {
    fn pause_worker_lease(status: SandboxStatus, lease: Option<&ActiveOpLease>, pause: &ActiveOpLease)
        requires lease_facts(pause).1 == MajorOpKind::PauseSandbox,
    {
        let settled = pause_command_worker_lease(SandboxStatus::Paused, Some(pause));
        assert(settled == Some(pause)); // checks pause_command_worker_lease_result with pause_worker_lease in lifecycle_command_worker::pause_origin_still_holds_the_exact_settled_pause_lease
        let running = pause_command_worker_lease(SandboxStatus::Active, Some(pause));
        assert(running.is_none());
        let selected = pause_command_worker_lease(status, lease);
        assert(selected.is_some() == ((status == SandboxStatus::Pausing || status == SandboxStatus::Paused)
            && (lease matches Some(current) && lease_facts(current).1 == MajorOpKind::PauseSandbox)));
        assert(selected.is_some() ==> selected == lease);
    }

    fn worker_parked_identity(origin: Option<CommandKey>, trigger: Option<CommandKey>, command: CommandKey) {
        proof! { reveal_strlit("agent"); reveal_strlit("another-agent"); }
        let exact = CommandKey { id: "command", agent: "agent" };
        let wrong_agent = CommandKey { id: "command", agent: "another-agent" };
        let wrong = lifecycle_command_held(exact, None, Some(wrong_agent));
        assert(!wrong); // checks lifecycle_command_worker_result with worker_parked_identity in lifecycle_command_worker::only_the_exact_reserved_agent_command_is_held
        let matched = lifecycle_command_held(exact, None, Some(exact));
        assert(matched);
        let held = lifecycle_command_held(command, origin, trigger);
        assert(held == ((origin matches Some(parked) && parked.id@ == command.id@ && parked.agent@ == command.agent@)
            || (trigger matches Some(parked) && parked.id@ == command.id@ && parked.agent@ == command.agent@)));
    }
}
}
