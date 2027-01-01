//! Layer 3 binding for native Pod ownership observation.

use cma_sandbox_adapter::native_cleanup_pod_metadata::{
    CleanupPodClaim, CleanupPodMember, CleanupPodObservation, CleanupPodWatch,
};

use super::{
    association::PoolAssociation, cleanup::CleanupObservation, cleanup_inventory::cleanup_error,
    model, AgentSandboxPools, NativePoolCleanup, Result,
};

impl AgentSandboxPools {
    // formal: blocked — Pass the original typed cleanup authority to the provider observation. | Layer 3 retained records and adapter errors | Keep all Claim, member and pool identities and map the exact provider result. | cleanup_inventory_tests::cleanup_succeeds_with_foreign_pool_and_foreign_cold_claim_orphans
    pub(super) async fn observe_cleanup_pods(
        &self,
        original: &NativePoolCleanup,
    ) -> Result<CleanupObservation> {
        let watch = CleanupPodWatch {
            pods: &self.pods,
            members: &self.members,
            namespace: &self.config.namespace,
            pool_name: model::pool_name,
        };
        let claim = original.claim.as_ref().map(|claim| {
            let pool = &claim.request.pool;
            CleanupPodClaim {
                name: &claim.name,
                uid: &claim.uid,
                sandbox_name: claim.sandbox_name.as_deref(),
                pool: PoolAssociation {
                    name: &pool.name,
                    uid: &pool.uid,
                    template_name: &pool.template_name,
                    template_uid: &pool.template_uid,
                    config_sha256: &pool.config_sha256,
                },
            }
        });
        watch
            .observe(
                claim,
                original.members.iter().map(|member| CleanupPodMember {
                    name: &member.name,
                    uid: &member.uid,
                    home_recorded: member.pvc_uid.is_some(),
                }),
            )
            .await
            .map(|observation| match observation {
                CleanupPodObservation::Pending(reason) => CleanupObservation::Pending(reason),
                CleanupPodObservation::Absent { pod_list_version } => {
                    CleanupObservation::Absent { pod_list_version }
                }
            })
            .map_err(cleanup_error)
    }
}
