use cma_operation_runner::ownership::{acquisition_placement_matches, AcquisitionPlacement};
use cma_types::{AgentId, SandboxId};
use vstd::prelude::*;

verus! {

pub fn check_acquisition_placement_consequences(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>,
) {
    let accepted = acquisition_placement_matches(requested, captured);
    if accepted {
        assert(captured is Some);
        let placement = captured.unwrap();
        assert(requested.agent.0@ == placement.agent.0@
            && requested.sandbox.0@ == placement.sandbox.0@);
    }
    let missing = acquisition_placement_matches(requested, None);
    assert(!missing);
}

pub fn check_acquisition_placement() {
    let agent = AgentId("agent".to_string());
    let sandbox = SandboxId("sandbox".to_string());
    let foreign_agent = AgentId("foreign-agent".to_string());
    let foreign_sandbox = SandboxId("foreign-sandbox".to_string());
    let requested = AcquisitionPlacement { agent: &agent, sandbox: &sandbox };
    let wrong_agent = AcquisitionPlacement { agent: &foreign_agent, ..requested };
    let wrong_sandbox = AcquisitionPlacement { sandbox: &foreign_sandbox, ..requested };
    let matched = acquisition_placement_matches(requested, Some(requested));
    let changed_agent = acquisition_placement_matches(requested, Some(wrong_agent));
    let changed_sandbox = acquisition_placement_matches(requested, Some(wrong_sandbox));
    let missing = acquisition_placement_matches(requested, None);
    assert(matched); // checks acquisition_placement_result with check_acquisition_placement in ownership::acquisition_requires_both_captured_placement_ids
    assert(!changed_agent && !changed_sandbox && !missing);
}

}
