use cma_core_store::sandbox_storage::image_update_dispatch::ingress::rules::image_update_ingress;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::SandboxStatus,
    OpExecPhase,
};
use vstd::prelude::*;

verus! {
    fn observed(kind: MajorOpKind, fence: u64) -> (lease: LeaseObservation<'static>)
        ensures lease.kind == kind, lease.fence == fence, lease.id@ == "stored-operation"@
    {
        LeaseObservation {
            id: "stored-operation",
            kind,
            fence,
            owner: "other-member",
            until_ms: 0,
            deadline_ms: 0,
            phase: OpExecPhase::FencingRollback,
            origin: 1,
        }
    }

    pub fn retains_exact_image_lookup(sandbox: &str, owner: &str, image: &str, fence: u64) {
        let direct = image_update_ingress(
            SandboxStatus::Rotating, Some(observed(MajorOpKind::UpdateSandboxImage, fence)),
            None, image, sandbox, owner,
        );
        assert(fence <= i64::MAX as u64 ==> (direct matches Ok(Some(plan)) && plan.fence.1 as int == fence as int)); // checks image_update_ingress_rule with image_update_ingress_client::retains_exact_image_lookup in image_update_ingress::routes_direct_and_deferred_updates_to_their_original_fields
        assert(fence > i64::MAX as u64 ==> (direct matches Err(error) && error@ == "in-flight image update fence exceeds the BSON integer range"@));
        assert(direct matches Ok(Some(plan)) ==> {
            &&& plan.conjunction@ == "$and"@
            &&& plan.target@[0].0@ == "op_image_update_target.operation_id"@ && plan.target@[0].1@ == "stored-operation"@
            &&& plan.target@[1].0@ == "op_image_update_target.target_image"@ && plan.target@[1].1@ == image@
            &&& plan.identity@[0].0@ == "_id"@ && plan.identity@[0].1@ == sandbox@
            &&& plan.identity@[1].0@ == "owner"@ && plan.identity@[1].1@ == owner@
            &&& plan.identity@[2].0@ == "status"@ && plan.identity@[2].1@ == "rotating"@
            &&& plan.identity@[3].0@ == "op_lease.op_id"@ && plan.identity@[3].1@ == "stored-operation"@
            &&& plan.fence.0@ == "op_lease.op_fence"@
            &&& plan.projection.0@ == "_id"@ && plan.projection.1 == 1
        });
        let deferred = image_update_ingress(
            SandboxStatus::Reviving, Some(observed(MajorOpKind::ReviveSandbox, 7)),
            Some("desired"), "desired", "sbx-a", "owner-a",
        );
        assert(deferred matches Ok(Some(plan)) && plan.fence.1 == 7 && plan.identity@[2].1@ == "reviving"@
            && plan.target@[0].0@ == "op_image_update_intent.first_leg_id"@ && plan.target@[0].1@ == "stored-operation"@
            && plan.target@[1].0@ == "op_image_update_intent.target_image"@ && plan.target@[1].1@ == "desired"@);
        proof { reveal_strlit("desired"); reveal_strlit("other-image"); }
        let changed = image_update_ingress(
            SandboxStatus::Reviving, Some(observed(MajorOpKind::ReviveSandbox, u64::MAX)),
            Some("desired"), "other-image", "sbx-a", "owner-a",
        );
        let wrong_kind = image_update_ingress(
            SandboxStatus::Rotating, Some(observed(MajorOpKind::ReviveSandbox, u64::MAX)),
            Some("desired"), "desired", "sbx-a", "owner-a",
        );
        let settled = image_update_ingress(
            SandboxStatus::Paused, Some(observed(MajorOpKind::UpdateSandboxImage, u64::MAX)),
            Some("desired"), "desired", "sbx-a", "owner-a",
        );
        let missing = image_update_ingress(SandboxStatus::Rotating, None, None, "desired", "sbx-a", "owner-a");
        assert((changed matches Ok(None)) && (wrong_kind matches Ok(None)) && (settled matches Ok(None)) && (missing matches Ok(None)));
    }
}
