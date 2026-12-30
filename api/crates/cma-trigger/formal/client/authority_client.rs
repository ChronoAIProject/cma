use cma_trigger::authority::*;
use cma_types::Capability;
use vstd::prelude::*;

verus! {

pub fn check_trigger_publish() {
    let caller = require_trigger_publisher(&[Capability::LaunchTriggers], 403u16);
    assert(caller == Err(403)); // checks trigger_publish_result with check_trigger_publish in trigger_capability_gate_preserves_exact_refusals
    let publisher = require_trigger_publisher(&[Capability::PublishTriggers], 403u16);
    assert(publisher == Ok(()));
}

pub fn check_trigger_launch() {
    let foreign = require_trigger_launcher(&[Capability::PublishTriggers], 403u16);
    assert(foreign == Err(403)); // checks trigger_launch_result with check_trigger_launch in trigger_capability_gate_preserves_exact_refusals
    let visitor = require_trigger_launcher(&[Capability::LaunchTriggers], 403u16);
    assert(visitor == Ok(()));
    let creator = require_trigger_launcher(&[Capability::CreateSandbox], 403u16);
    assert(creator == Ok(()));
}

}
