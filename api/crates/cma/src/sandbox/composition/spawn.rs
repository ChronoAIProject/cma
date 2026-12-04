use super::SandboxLifecycleComposition;
use crate::shutdown::ShutdownCoordinator;

impl SandboxLifecycleComposition {
    pub(crate) fn spawn(
        self,
        shutdown: &mut ShutdownCoordinator,
        workers: &crate::worker_supervision::Workers,
    ) {
        if let Some(lifecycle) = self.inline_lifecycle {
            shutdown.register_lifecycle(lifecycle);
        }
        if let Some(scheduler) = self.capacity_recovery {
            shutdown.push(
                "agent_capacity_recovery",
                scheduler
                    .spawn_supervised(shutdown.subscribe(), workers.get("agent_capacity_recovery")),
            );
        }
        if let Some(scheduler) = self.retirement_wakes {
            let name = "sandbox_retirement_wakes";
            shutdown.push(
                name,
                scheduler.spawn_supervised(shutdown.subscribe(), workers.get(name)),
            );
        }
        if let Some(worker) = self.stale_turns {
            shutdown.push(
                "agent_stale_turn_reconciliation",
                worker.spawn(
                    shutdown.subscribe(),
                    workers.get("agent_stale_turn_reconciliation"),
                ),
            );
        }
        shutdown.push(
            "agent_turn_timeout",
            self.turn_timeouts
                .spawn(shutdown.subscribe(), workers.get("agent_turn_timeout")),
        );
        shutdown.push(
            "legacy_warmup_cleanup",
            self.warmup.spawn(shutdown.subscribe()),
        );
        let signal = shutdown.subscribe();
        shutdown.push(
            "sandbox_reconciliation",
            self.reconciliation
                .spawn_supervised(signal, workers.get("sandbox_reconciliation")),
        );
        shutdown.push(
            "agents",
            self.agent
                .spawn_supervised(shutdown.subscribe(), workers.get("agents")),
        );
        shutdown.push("agent_titles", self.titles.spawn(shutdown.subscribe()));
        shutdown.push(
            "sandbox_funding_renewal",
            self.funding_renewal.spawn(shutdown.subscribe()),
        );
        shutdown.push(
            "agent_suggestions",
            self.suggestions.spawn(shutdown.subscribe()),
        );
        for (scheduler, name) in [(self.sandbox, "sandboxes"), (self.workspace, "workspaces")] {
            let signal = shutdown.subscribe();
            shutdown.push(name, scheduler.spawn_supervised(signal, workers.get(name)));
        }
    }
}
