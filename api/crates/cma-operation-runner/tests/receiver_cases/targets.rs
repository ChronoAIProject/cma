use cma_operation_runner::{
    fenced_timeout::{
        OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
    },
    receiver::targets::{
        ReceiverParentRecord, ReceiverTarget, ReceiverTargetHome, ReceiverTargetParent,
    },
};
use cma_sandbox_adapter::{
    agent_sandbox::NativePoolClaim, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy,
    HomeVolumeReceipt, HomeVolumeRequest,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    runtime_binding::RuntimeBinding,
    status::SandboxStatus,
};
use cma_types::{DeterministicKeyTree, SandboxId};
use std::cell::RefCell;

struct Parent {
    id: SandboxId,
    status: SandboxStatus,
    binding: Option<RuntimeBinding>,
    attachment: HomeVolumeAttachment,
    valid_home: bool,
    calls: RefCell<Vec<&'static str>>,
}

impl ReceiverTargetParent for Parent {
    type ValidationError = ();

    fn record(&self) -> ReceiverParentRecord<'_> {
        ReceiverParentRecord {
            id: &self.id,
            owner: "owner",
            status: self.status,
            lease: None,
            runtime: self.binding.as_ref(),
            suspended_runtime: None,
        }
    }

    fn home(&self) -> Option<impl ReceiverTargetHome + '_> {
        self.calls.borrow_mut().push("home");
        Some(self)
    }

    fn validate_quiescent_recovery(&self) -> Option<Result<(), ()>> {
        panic!("the allocated and active paths do not read update recovery")
    }
}

impl ReceiverTargetHome for &Parent {
    type ValidationError = ();

    fn validate(&self, sandbox: &SandboxId) -> Result<(), ()> {
        self.calls.borrow_mut().push("validate");
        assert_eq!(sandbox.as_str(), "sandbox");
        self.valid_home.then_some(()).ok_or(())
    }

    fn attachment(&self) -> Option<HomeVolumeAttachment> {
        self.calls.borrow_mut().push("attachment");
        Some(self.attachment.clone())
    }

    fn has_native_reservation(&self) -> bool {
        self.calls.borrow_mut().push("native");
        false
    }

    fn retained_native_claim(&self) -> Option<&NativePoolClaim> {
        panic!("the plain allocation never reads a native claim")
    }

    fn same_template_policy(&self, _: &NativePoolClaim, _: &NativePoolClaim) -> bool {
        panic!("the plain allocation never compares a native policy")
    }
}

/// The Home of `sandbox` on fixture storage.
pub(super) fn home_attachment(sandbox: &SandboxId) -> HomeVolumeAttachment {
    let request = HomeVolumeRequest {
        volume_id: "fixture-home".into(),
        sandbox_id: sandbox.as_str().into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "fixture-class".into(),
            capacity_gib: 4,
            template_name: "fixture-template".into(),
            template_generation: "1".into(),
        },
        scope: None,
    };
    HomeVolumeAttachment {
        receipt: HomeVolumeReceipt {
            native_authority: None,
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "fixture-storage".into(),
            storage_generation: "1".into(),
        },
        request,
    }
}

#[test]
fn receiver_targets_read_home_only_after_their_route_qualifies() {
    let id = SandboxId("sandbox".into());
    let attachment = home_attachment(&id);
    let home = attachment.identity().unwrap();
    let boot = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let binding = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "fixture-release".into(),
        provision_generation: Some(3),
        boot_id: Some(boot.into()),
        bound_at: "2026-01-01T00:00:00Z".into(),
    };
    let allocation_id = DeterministicKeyTree::runtime_allocation_name(id.as_str());
    let mut ctx = OperationContext {
        sandbox_id: id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-create".into(),
            MajorOpKind::ProvisionSandbox,
            "manager".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 7,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: allocation_id.clone(),
            claim: None,
            controller: Some(ProviderObjectVersion {
                uid: "controller".into(),
                resource_version: "1".into(),
            }),
        },
    };
    let mut parent = Parent {
        id,
        status: SandboxStatus::Provisioning,
        binding: Some(binding),
        attachment,
        valid_home: false,
        calls: RefCell::new(Vec::new()),
    };

    assert!(ReceiverTarget::active(&parent, "manager", 7).is_none());
    assert!(ReceiverTarget::allocated_operation(&ctx, &parent).is_none());
    assert!(parent.calls.take().is_empty());

    ctx.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id,
        claim: None,
        controller: None,
    };
    assert!(ReceiverTarget::allocated_operation(&ctx, &parent).is_none());
    assert_eq!(parent.calls.take(), ["home", "validate"]);

    parent.valid_home = true;
    ctx.runtime_generation = 4;
    assert!(ReceiverTarget::allocated_operation(&ctx, &parent).is_none());
    assert_eq!(
        parent.calls.take(),
        ["home", "validate", "attachment", "native"]
    );

    ctx.runtime_generation = 3;
    let target = ReceiverTarget::allocated_operation(&ctx, &parent).unwrap();
    assert_eq!(
        parent.calls.take(),
        ["home", "validate", "attachment", "native"]
    );
    assert_eq!(target.handle.as_str(), "runtime");
    assert_eq!(target.runtime.sandbox_id, "sandbox");
    assert_eq!(target.runtime.generation, 3);
    assert_eq!(target.runtime.boot_id, boot);
    assert_eq!(target.runtime.home_identity, home);
    assert_eq!((target.member.as_str(), target.epoch), ("manager", 7));

    parent.status = SandboxStatus::Active;
    let target = ReceiverTarget::active(&parent, "other-manager", 11).unwrap();
    assert_eq!(parent.calls.take(), ["home", "attachment"]);
    assert_eq!(
        (target.member.as_str(), target.epoch),
        ("other-manager", 11)
    );
    assert_eq!(target.runtime.home_identity, home);
}
