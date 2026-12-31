use cma_sandbox_domain::store::agent_restart::{AgentRestartSource, AgentRuntimeLineage};
use cma_types::SandboxId;
use vstd::prelude::*;

verus! {

pub fn check_restart_source_runtime(mut source: AgentRestartSource) {
    source.stop.runtime.boot_id = "stopped".to_owned();
    source.qualified_runtime = None;
    let stopped = source.runtime();
    assert(stopped.boot_id@ == "stopped"@);

    source.qualified_runtime = Some(AgentRuntimeLineage {
        sandbox_id: SandboxId("qualified-sandbox".to_owned()),
        generation: 1,
        home_identity: "qualified-home".to_owned(),
        boot_id: "qualified".to_owned(),
    });
    let retained = source.runtime();
    assert(retained.boot_id@ == "qualified"@); // checks restart_source_runtime_rule with agent_restart_client::check_restart_source_runtime in store_cases::restart_runtime_prefers_the_exact_qualified_lineage
    assert(retained.generation == 1 && retained.home_identity@ == "qualified-home"@);
}

}
