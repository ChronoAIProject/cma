use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_startup_binding_route_rule() {
    let missing = startup_binding_route(SandboxStatus::Rotating, false, Some(MajorOpKind::UpdateSandboxImage));
    assert(missing == BindingRoute::RetireHold); // checks startup_binding_route_rule with reconciliation_startup_binding_client::check_startup_binding_route_rule in reconciliation_loss::startup_binding_route_preserves_page_branches
    let updating = startup_binding_route(SandboxStatus::Rotating, true, Some(MajorOpKind::UpdateSandboxImage));
    assert(updating == BindingRoute::KeepImageHold);
    let other_op = startup_binding_route(SandboxStatus::Rotating, true, Some(MajorOpKind::ReviveSandbox));
    assert(other_op == BindingRoute::Inspect);
    let reviving = startup_binding_route(SandboxStatus::Reviving, false, None);
    assert(reviving == BindingRoute::ResumeRevive);
    let paused = startup_binding_route(SandboxStatus::Paused, false, None);
    assert(paused == BindingRoute::AdmitRevive);
    let terminal = startup_binding_route(SandboxStatus::Retiring, true, None);
    assert(terminal == BindingRoute::RetireHold);
    let attached = startup_binding_route(SandboxStatus::Reviving, true, None);
    assert(attached == BindingRoute::Inspect);
}
}
