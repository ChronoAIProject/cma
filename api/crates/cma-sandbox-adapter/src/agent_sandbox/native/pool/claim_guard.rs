//! Layer 3 poll and provider ports for native Claim readiness.

use crate::{
    pool_claim_guard::{observe_pool_claim, PoolClaimGuardError},
    pool_claim_guard_policy::pool_claim_guard_enabled,
};

use super::{api_error, AgentSandboxPools, NativePoolClaim};
use super::super::claim_guard;
use cma_sandbox_contract::error::{AdapterError, Result};

impl AgentSandboxPools {
    // formal: blocked — Poll the original native Claim before adopting Home. | Kubernetes observations and the bounded readiness wait | Apply the checked enable flag and use the same Claim lookup and member and Pod validators before sampling. | agent_sandbox::pool::claim_guard_tests::changed_claim_and_member_owner_are_rejected_without_effects
    pub(super) async fn guard_claim_ready(&self, original: &NativePoolClaim) -> Result<()> {
        if !pool_claim_guard_enabled(
            self.config.native_claim_guard_enabled,
            original.request.home.policy.is_native_vct(),
        ) {
            return Ok(());
        }
        claim_guard::wait_home(|| async {
            observe_pool_claim(
                &self.members,
                &self.pods,
                self.observe_claim(original),
                |member, claim| self.member_owned(member, claim),
                |pod, name, uid| super::super::model::owned_pod(pod, &self.config, name, uid),
                claim_guard::sample,
            )
            .await
            .map_err(guard_error)
        })
        .await
        .map(|_| ())
    }
}

// formal: blocked — Preserve the existing provider, sample and ownership errors through the Layer 3 port. | Kubernetes Error and original Layer 3 errors | Missing and foreign Pods share the exact unavailable reason. Keep malformed Pod and unassigned Claim distinct. | agent_sandbox::pool::claim_guard::tests::guard_error_preserves_every_raw_variant
pub(super) fn guard_error(error: PoolClaimGuardError<AdapterError>) -> AdapterError {
    match error {
        PoolClaimGuardError::Provider(error) => api_error(error),
        PoolClaimGuardError::Authority(error) => error,
        PoolClaimGuardError::Unassigned => {
            super::unavailable("native claim has no assigned Sandbox")
        }
        PoolClaimGuardError::PodUnavailable => {
            super::unavailable("native claim needs exactly one owned Pod")
        }
        PoolClaimGuardError::MalformedPod => super::rejected("invalid guarded Pod"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_error_preserves_every_raw_variant() {
        for (code, reason, expected) in [
            (
                429,
                "TooManyRequests",
                AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
            ),
            (
                409,
                "Conflict",
                AdapterError::Unavailable(
                    "Kubernetes Sandbox resource changed; retry after revalidation".into(),
                ),
            ),
            (
                409,
                "AlreadyExists",
                AdapterError::Rejected("Kubernetes rejected Sandbox operation (409)".into()),
            ),
            (
                403,
                "Forbidden",
                AdapterError::Rejected("Kubernetes rejected Sandbox operation (403)".into()),
            ),
            (
                500,
                "InternalError",
                AdapterError::Unavailable("Kubernetes Sandbox operation failed".into()),
            ),
        ] {
            let response = serde_json::from_value(serde_json::json!({
                "status":"Failure", "message":"provider fixture", "reason":reason, "code":code,
            }))
            .unwrap();
            assert_eq!(
                guard_error(PoolClaimGuardError::Provider(kube::Error::Api(response))),
                expected,
                "{code} {reason}",
            );
        }

        let authority = AdapterError::StaleFence { current_fence: 42 };
        assert_eq!(
            guard_error(PoolClaimGuardError::Authority(authority.clone())),
            authority,
        );
        assert_eq!(
            guard_error(PoolClaimGuardError::Unassigned),
            AdapterError::Unavailable("native claim has no assigned Sandbox".into()),
        );
        assert_eq!(
            guard_error(PoolClaimGuardError::PodUnavailable),
            AdapterError::Unavailable("native claim needs exactly one owned Pod".into()),
        );
        assert_eq!(
            guard_error(PoolClaimGuardError::MalformedPod),
            AdapterError::Rejected("invalid guarded Pod".into()),
        );
    }
}
