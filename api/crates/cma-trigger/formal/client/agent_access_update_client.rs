use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use cma_trigger::agent_access_update_rules::*;
use vstd::prelude::*;

verus! {

fn runtime() -> (result: AccessRuntime<'static>)
    ensures result.boot is None, result.id@ == "runtime"@, result.version@ == "version"@,
        result.generation == Some(7u64), result.bound_at@ == "bound"@,
{
    AccessRuntime { boot: None, id: "runtime", version: "version", generation: Some(7), bound_at: "bound" }
}

pub fn check_access_scope_update() {
    let services: [&str; 0] = [];
    let expected = ApprovedAccessUpdate {
        runtime: runtime(), operation_fence: Some(2), scope_revision: Some(7),
        generation_floor: 4, owner: "owner", services: &services, connection: None,
    };
    let current = runtime();
    let scope = ObservedAccessScope {
        revision: 9, generation_floor: 4, owner: "owner", services: &services, connection: None,
    };
    let skipped = access_scope_update_matches(expected, ObservedAccessUpdate {
        runtime: Some(current), status: SandboxStatus::Active,
        operation: Some((MajorOpKind::ReviveSandbox, 2)), scope: Some(scope),
    });
    assert(!skipped); // checks access_scope_update_result with check_access_scope_update in access_update_requires_exact_scope_and_delivered_generation

    let expected = ApprovedAccessUpdate {
        runtime: runtime(), operation_fence: Some(0), scope_revision: None,
        generation_floor: 4, owner: "owner", services: &services, connection: None,
    };
    let current = runtime();
    let scope = ObservedAccessScope {
        revision: 1, generation_floor: 4, owner: "owner", services: &services, connection: None,
    };
    let accepted = access_scope_update_matches(expected, ObservedAccessUpdate {
        runtime: Some(current), status: SandboxStatus::Active, operation: None, scope: Some(scope),
    });
    assert(accepted);
}

pub fn check_access_update_evidence(runtime: u8, floor: u64) {
    let missing = access_update_evidence(Some(runtime), None, 19u8);
    assert(missing == Err(19u8)); // checks access_update_evidence_result with check_access_update_evidence in access_update_requires_exact_scope_and_delivered_generation
    let exact = access_update_evidence(Some(runtime), Some(floor), 19u8);
    assert(exact == Ok((runtime, floor)));
}

fn delivery<'a>(generation: u64) -> (result: AccessDelivery<'a>)
    ensures result.status == SandboxStatus::Active,
        !result.checkpoint && !result.pending_credential && !result.work_lease,
        result.delivered && !result.revocation_debt,
        result.credential_generation == Some(generation), result.agent@ == "agent"@,
        access_maybe_text(result.conversation) == Some("conversation"@),
        result.conversation_generation == Some(2u64),
{
    AccessDelivery {
        status: SandboxStatus::Active, checkpoint: false, pending_credential: false, work_lease: false,
        delivered: true, revocation_debt: false, credential_generation: Some(generation),
        agent: "agent", conversation: Some("conversation"), conversation_generation: Some(2),
    }
}

pub fn check_access_delivery_lease(lease: u64) {
    let stale = access_delivery_lease("agent", "conversation", 7, delivery(7), Some(lease), 19u8);
    assert(stale == Ok(None)); // checks access_delivery_result with check_access_delivery_lease in access_update_requires_exact_scope_and_delivered_generation
    let missing = access_delivery_lease::<u64, u8>("agent", "conversation", 7, delivery(8), None, 19u8);
    assert(missing == Err(19u8));
    let ready = access_delivery_lease("agent", "conversation", 7, delivery(8), Some(lease), 19u8);
    assert(ready == Ok(Some(lease)));
}

}
