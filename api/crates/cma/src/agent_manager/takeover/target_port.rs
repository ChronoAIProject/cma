use cma_operation_runner::receiver::targets::{
    ReceiverParentRecord, ReceiverReopenReceipt, ReceiverTargetHome, ReceiverTargetParent,
};
use layer2_core::{
    sandbox::{RetainedReopenReceipt, Sandbox, SandboxHome, SandboxModelError},
    SandboxId,
};
use layer3_adapter::{agent_sandbox::NativePoolClaim, HomeVolumeAttachment};

pub(super) struct TakeoverParent<'a>(pub(super) &'a Sandbox);

struct TakeoverHome<'a>(&'a SandboxHome);

impl ReceiverTargetParent for TakeoverParent<'_> {
    type ValidationError = SandboxModelError;

    // formal: no decision — Borrow the status, lease and binding fields of the exact decoded Sandbox.
    fn record(&self) -> ReceiverParentRecord<'_> {
        let parent = self.0;
        ReceiverParentRecord {
            id: &parent.id,
            owner: parent.owner.as_str(),
            status: parent.status,
            lease: parent.operation_lease(),
            runtime: parent.runtime.as_ref(),
            suspended_runtime: parent.lifecycle.suspended_runtime.as_deref(),
        }
    }

    // formal: no decision — Borrow the Home belonging to this exact Sandbox.
    fn home(&self) -> Option<impl ReceiverTargetHome + '_> {
        self.0.lifecycle.home.as_deref().map(TakeoverHome)
    }

    // formal: blocked — Observe the recovery receipt and delegate its existing aggregate validator. Runner image_update_replacement owns source and target qualification. | agent_manager::takeover::tests::a_suspended_image_source_needs_the_valid_receipt_of_its_own_recovery
    fn validate_quiescent_recovery(&self) -> Option<Result<(), Self::ValidationError>> {
        let recovery = self.0.lifecycle.unpublished_recovery.as_ref()?;
        recovery.quiescence.as_ref()?;
        Some(recovery.validate_for(self.0))
    }
}

impl ReceiverTargetHome for TakeoverHome<'_> {
    type ValidationError = SandboxModelError;

    // formal: no decision — Use the existing Home validator for the supplied Sandbox.
    fn validate(&self, sandbox: &SandboxId) -> Result<(), Self::ValidationError> {
        self.0.validate(sandbox)
    }

    // formal: no decision — Forward the bound attachment from the legacy Home.
    fn attachment(&self) -> Option<HomeVolumeAttachment> {
        self.0.attachment()
    }

    // formal: no decision — Observe whether the Home still has a native reservation.
    fn has_native_reservation(&self) -> bool {
        self.0.native_pool.is_some()
    }

    // formal: no decision — Forward the existing retained-claim observation.
    fn retained_native_claim(&self) -> Option<&NativePoolClaim> {
        self.0.retained_native_claim()
    }

    // formal: blocked — Compare the complete generated Kubernetes policy records. Runner receiver_native_claim_matches consumes this observation with the remaining claim coordinates. | agent_manager::takeover::target_port::tests::native_policy_requires_the_complete_retained_template
    fn same_template_policy(&self, stored: &NativePoolClaim, attached: &NativePoolClaim) -> bool {
        stored.request.pool.pod_policy.template_network_policy
            == attached.request.pool.pod_policy.template_network_policy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::agent_sandbox::NativeTemplateNetworkPolicy;

    #[test]
    fn native_policy_requires_the_complete_retained_template() {
        let home = super::super::tests::home::native_home(&SandboxId("policy-sandbox".into()));
        let stored = home.retained_native_claim().unwrap();
        let mut changed = stored.clone();
        changed.request.pool.pod_policy.template_network_policy =
            Some(NativeTemplateNetworkPolicy::parse(r#"{"ingress":[],"egress":[]}"#).unwrap());
        let port = TakeoverHome(&home);
        assert!(port.same_template_policy(stored, stored));
        assert!(!port.same_template_policy(stored, &changed));
        assert!(port.same_template_policy(&changed, &changed));

        let mut first = stored.clone();
        first.request.pool.pod_policy.template_network_policy = Some(
            NativeTemplateNetworkPolicy::parse(
                r#"{"ingress":[],"egress":[{"to":[{"ipBlock":{"cidr":"10.0.0.0/8"}}]}]}"#,
            )
            .unwrap(),
        );
        let equal = first.clone();
        let mut other = first.clone();
        other.request.pool.pod_policy.template_network_policy = Some(
            NativeTemplateNetworkPolicy::parse(
                r#"{"ingress":[],"egress":[{"to":[{"ipBlock":{"cidr":"11.0.0.0/8"}}]}]}"#,
            )
            .unwrap(),
        );
        assert!(port.same_template_policy(&first, &equal));
        assert!(!port.same_template_policy(&first, &other));
    }
}

// formal: no decision — Borrow all qualifying coordinates from the same retained receipt.
pub(super) fn reopen_receipt(receipt: &RetainedReopenReceipt) -> ReceiverReopenReceipt<'_> {
    ReceiverReopenReceipt {
        sandbox: &receipt.sandbox_id,
        owner: receipt.owner.as_str(),
        operation_id: &receipt.accepted.operation_id,
        binding: &receipt.proof.expected_runtime,
        home: &receipt.proof.home_identity,
        boot: &receipt.proof.observed_boot,
    }
}
