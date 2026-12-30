#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::lease::lease_facts;

verus! {
    pub open spec fn pause_command_worker_lease_result(
        status: SandboxStatus, lease: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
    ) -> bool {
        let parked = (status == SandboxStatus::Pausing || status == SandboxStatus::Paused)
            && (lease matches Some(current) && lease_facts(current).1 == MajorOpKind::PauseSandbox);
        if parked { result == lease } else { result.is_none() }
    }

    pub open spec fn worker_key_matches(command: CommandKey, stored: Option<CommandKey>) -> bool {
        stored matches Some(parked) && parked.id@ == command.id@ && parked.agent@ == command.agent@
    }

    pub open spec fn lifecycle_command_worker_result(
        command: CommandKey, origin: Option<CommandKey>, trigger: Option<CommandKey>, result: bool,
    ) -> bool {
        result <==> worker_key_matches(command, origin) || worker_key_matches(command, trigger)
    }
}
