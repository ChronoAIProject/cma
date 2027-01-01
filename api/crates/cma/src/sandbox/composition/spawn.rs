use super::SandboxLifecycleComposition;
use crate::shutdown::ShutdownCoordinator;
use cma_sandbox_ops::sandbox_worker_registration::register_sandbox_workers;
use cma_sandbox_ops::sandbox_worker_registration_rules::SandboxWorkerRegistration;

impl SandboxLifecycleComposition {
    // formal: blocked — Bind each proved registration to its original concrete scheduler, supervisor and shutdown coordinator. | Tokio task and shutdown controllers | register_sandbox_workers | lifecycle_readiness::sandbox_worker_roster_keeps_the_original_order
    pub(crate) fn spawn(
        mut self,
        shutdown: &mut ShutdownCoordinator,
        workers: &crate::worker_supervision::Workers,
    ) {
        use SandboxWorkerRegistration::*;

        let mut turns = Some(self.turn_timeouts);
        let mut reconciliation = Some(self.reconciliation);
        let mut agents = Some(self.agent);
        let mut titles = Some(self.titles);
        let mut funding = Some(self.funding_renewal);
        let mut suggestions = Some(self.suggestions);
        let mut sandboxes = Some(self.sandbox);
        let mut workspaces = Some(self.workspace);

        register_sandbox_workers(
            self.inline_lifecycle.is_some(),
            self.capacity_recovery.is_some(),
            self.retirement_wakes.is_some(),
            self.stale_turns.is_some(),
            |kind| match kind {
                InlineLifecycle => shutdown.register_lifecycle(
                    self.inline_lifecycle
                        .take()
                        .expect("registered inline lifecycle"),
                ),
                AgentCapacityRecovery => {
                    let worker = self
                        .capacity_recovery
                        .take()
                        .expect("registered Agent capacity recovery");
                    let name = "agent_capacity_recovery";
                    shutdown.push(
                        name,
                        worker.spawn_supervised(shutdown.subscribe(), workers.get(name)),
                    );
                }
                SandboxRetirementWakes => {
                    let worker = self
                        .retirement_wakes
                        .take()
                        .expect("registered Sandbox retirement wakes");
                    let name = "sandbox_retirement_wakes";
                    shutdown.push(
                        name,
                        worker.spawn_supervised(shutdown.subscribe(), workers.get(name)),
                    );
                }
                AgentStaleTurnReconciliation => {
                    let worker = self
                        .stale_turns
                        .take()
                        .expect("registered stale Agent turns");
                    let name = "agent_stale_turn_reconciliation";
                    shutdown.push(name, worker.spawn(shutdown.subscribe(), workers.get(name)));
                }
                AgentTurnTimeout => {
                    let worker = turns.take().expect("register Agent turn timeout once");
                    let name = "agent_turn_timeout";
                    shutdown.push(name, worker.spawn(shutdown.subscribe(), workers.get(name)));
                }
                SandboxReconciliation => {
                    let worker = reconciliation
                        .take()
                        .expect("register Sandbox reconciliation once");
                    let name = "sandbox_reconciliation";
                    let signal = shutdown.subscribe();
                    shutdown.push(name, worker.spawn_supervised(signal, workers.get(name)));
                }
                Agents => {
                    let worker = agents.take().expect("register Agents once");
                    shutdown.push(
                        "agents",
                        worker.spawn_supervised(shutdown.subscribe(), workers.get("agents")),
                    );
                }
                AgentTitles => shutdown.push(
                    "agent_titles",
                    titles
                        .take()
                        .expect("register Agent titles once")
                        .spawn(shutdown.subscribe()),
                ),
                SandboxFundingRenewal => shutdown.push(
                    "sandbox_funding_renewal",
                    funding
                        .take()
                        .expect("register Sandbox funding renewal once")
                        .spawn(shutdown.subscribe()),
                ),
                AgentSuggestions => shutdown.push(
                    "agent_suggestions",
                    suggestions
                        .take()
                        .expect("register Agent suggestions once")
                        .spawn(shutdown.subscribe()),
                ),
                Sandboxes => {
                    let worker = sandboxes.take().expect("register Sandboxes once");
                    let signal = shutdown.subscribe();
                    shutdown.push(
                        "sandboxes",
                        worker.spawn_supervised(signal, workers.get("sandboxes")),
                    );
                }
                Workspaces => {
                    let worker = workspaces.take().expect("register Workspaces once");
                    let signal = shutdown.subscribe();
                    shutdown.push(
                        "workspaces",
                        worker.spawn_supervised(signal, workers.get("workspaces")),
                    );
                }
            },
        );
    }
}
