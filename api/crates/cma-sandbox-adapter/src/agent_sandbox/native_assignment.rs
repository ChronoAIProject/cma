//! Deliver native assignment only under the original qualified runtime evidence.

use kube::{api::DynamicObject, ResourceExt};
use std::future::Future;

use super::{
    model_pod_binding::PodBinding,
    native_assignment_policy::{
        native_assignment_can_deliver, native_assignment_fresh_proof,
        native_assignment_post_observation, native_assignment_precedence,
    },
    native_runtime_proof::NativeRuntimeProof,
    provision_timing::ProvisionTiming,
};

// formal: blocked — Run the original preflight observations, send once, and qualify the original fresh runtime proof after delivery. | Original Kubernetes and runtime callbacks, PodBinding and timing | Preserve the exact arguments and outcome order, with no extra read for the pool-image path. | native_assignment::native_assignment_preserves_the_preflight_and_post_delivery_evidence
pub async fn assign_native_runtime<E: Clone, T, Read, Delivery, Policy, Proof>(
    member: &DynamicObject,
    expected: &PodBinding,
    pool_image: bool,
    policy: Policy,
    validate_assignment: impl FnOnce() -> Result<(), E>,
    validate_pool_image: impl FnOnce() -> Result<(), E>,
    mut read_proof: impl FnMut() -> Read,
    evidence: impl Fn(&Proof) -> &NativeRuntimeProof,
    binding_hold: impl FnOnce(&E) -> bool,
    complete_policy: impl FnOnce(&DynamicObject, Result<(), E>) -> Result<(), E>,
    deliver: impl FnOnce() -> Delivery,
    rejected: impl Fn(&str) -> E,
) -> Result<T, E>
where
    Read: Future<Output = Result<Proof, E>>,
    Delivery: Future<Output = Result<T, E>>,
    Policy: Future<Output = Result<(), E>>,
{
    let mut timing = ProvisionTiming::new();
    let (policy, before) = tokio::join!(policy, async {
        validate_assignment()?;
        if native_assignment_fresh_proof(pool_image) {
            read_proof().await.map(Some)
        } else {
            validate_pool_image()?;
            Ok(None)
        }
    });
    let before = before.map_err(|error| {
        let policy_error = policy
            .as_ref()
            .err()
            .map(|error| (error, binding_hold(error)));
        match native_assignment_precedence(policy_error, error) {
            Ok(policy_error) => policy_error.clone(),
            Err(error) => error,
        }
    })?;
    let before = before.as_ref().map(&evidence);
    complete_policy(before.map_or(member, NativeRuntimeProof::member), policy)?;
    if !native_assignment_can_deliver(before.map(|proof| proof.pod() == expected)) {
        return Err(rejected("Sandbox Pod changed before runtime assignment"));
    }
    timing.completed("assignment_before_proof");
    let receipt = deliver().await?;
    timing.completed("assignment_delivery");
    if let Some(before) = before {
        let after = read_proof().await?;
        let after = evidence(&after);
        if !native_assignment_post_observation(
            after.pod() == expected,
            before.member().annotations() == after.member().annotations(),
            before.member().data["spec"] == after.member().data["spec"],
        ) {
            return Err(rejected("Sandbox changed during runtime assignment"));
        }
        timing.completed("assignment_after_proof");
    }
    Ok(receipt)
}
