use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_ops::desktop_prepared_rules::{
    desktop_agent_ready, desktop_parent, desktop_pool, desktop_preparation_route,
    desktop_probe_image, desktop_image_admission, DesktopImageAdmission, DesktopProbe,
};
use cma_sandbox_ops::lifecycle_authority_rules::ContextualParent;
use vstd::prelude::*;

verus! {

pub fn check_desktop_preparation_route_rule() {
    let ready = desktop_preparation_route(true, false);
    let ready_desktop = desktop_preparation_route(true, true);
    let pending = desktop_preparation_route(false, false);
    let pending_desktop = desktop_preparation_route(false, true);
    assert(ready is Complete && ready_desktop is ReportPair && pending is Wait && pending_desktop is ReportAndWait); // checks desktop_preparation_route_rule with check_desktop_preparation_route_rule in lifecycle_readiness::desktop_preparation_keeps_the_original_effects
}

pub fn check_desktop_parent_rule() {
    let both = desktop_parent(Some("workspace"), Some("sandbox"));
    let sandbox = desktop_parent(None, Some("sandbox"));
    let fresh = desktop_parent(None, None);
    let ghost exact = fresh is NoParent
        && match both { ContextualParent::Workspace(id) => id@ == "workspace"@, _ => false }
        && match sandbox { ContextualParent::Sandbox(id) => id@ == "sandbox"@, _ => false };
    assert(exact); // checks desktop_parent_rule with check_desktop_parent_rule in lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
}

pub fn check_desktop_pool_rule() {
    let sandbox = desktop_pool(None, Some("sandbox"), true);
    let workspace = desktop_pool(Some("workspace"), None, false);
    let machine = desktop_pool(None, None, true);
    let agent = desktop_pool(None, None, false);
    assert(sandbox is Existing && workspace is Existing && machine is Machine && agent is Agent); // checks desktop_pool_rule with check_desktop_pool_rule in lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
}

pub fn check_desktop_probe_image_rule() {
    let available = desktop_probe_image(DesktopProbe::Available, None, None);
    let retained = desktop_probe_image(DesktopProbe::Available, Some("workspace"), None);
    let retry = desktop_probe_image(DesktopProbe::TemporarilyUnavailable, None, Some("sandbox"));
    let unsupported = desktop_probe_image(DesktopProbe::Unsupported, Some("workspace"), None);
    let ghost exact = available is CapabilityImage && retained is RetainedImage
        && retry is Unavailable && unsupported is Unsupported;
    assert(exact); // checks desktop_probe_image_rule with check_desktop_probe_image_rule in lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
}

pub fn check_desktop_agent_ready_rule() {
    let starting = desktop_agent_ready(AgentStatus::Starting);
    let paused = desktop_agent_ready(AgentStatus::Paused);
    let failed = desktop_agent_ready(AgentStatus::Failed);
    assert(!starting && paused && !failed); // checks desktop_agent_ready_rule with check_desktop_agent_ready_rule in lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
}

pub fn check_desktop_image_admission_rule() {
    let existing = desktop_image_admission(false, Some(41u64));
    let pending = desktop_image_admission(true, Some(72u64));
    let ghost exact = existing == DesktopImageAdmission::Keep(Some(41u64))
        && pending == DesktopImageAdmission::Inspect(Some(72u64));
    assert(exact); // checks desktop_image_admission_rule with check_desktop_image_admission_rule in lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
}

}
