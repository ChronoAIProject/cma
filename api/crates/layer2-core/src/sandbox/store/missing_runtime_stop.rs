use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus};

use super::agent_restart::AgentRuntimeLineage;

/// Eligibility for a provider absence check. The retained receipt identifies the
/// last generation, but only the provider can confirm that it has disappeared.
pub fn missing_runtime_stop_is_eligible(agent: &Agent, sandbox: &Sandbox) -> bool {
    let Some(generation) = missing_runtime_parent_generation(sandbox) else {
        return false;
    };
    agent.status == AgentStatus::Stopping
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StopAgent && lease.phase == OpExecPhase::Executing
        })
        && agent.requested_stop_reason.is_some()
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.conversation_id.is_some()
        && agent.conversation.runtime_generation == Some(generation)
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
}

/// Eligibility for settling an admitted dispatched restart teardown after the
/// parent's native runtime binding was already stripped or torn down from Pause.
/// Still requires exact native retained-home lineage and fresh provider absence.
pub fn missing_runtime_restart_teardown_is_eligible(
    agent: &Agent,
    sandbox: &Sandbox,
    source_runtime: &AgentRuntimeLineage,
) -> bool {
    let Some(generation) = missing_runtime_parent_generation(sandbox) else {
        return false;
    };
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    agent.status == AgentStatus::Restarting
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::RestartAgent
                && lease.phase == OpExecPhase::FencingRollback
        })
        && agent.ready_at.is_some()
        && agent.requested_stop_reason.is_some()
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.conversation_id.is_some()
        && agent
            .conversation
            .runtime_generation
            .is_some_and(|agent_generation| agent_generation > 0)
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
        && source_runtime.sandbox_id == sandbox.id
        && source_runtime.generation == generation
        && home_identity.as_ref() == Some(&source_runtime.home_identity)
        && !source_runtime.boot_id.trim().is_empty()
}

fn missing_runtime_parent_generation(sandbox: &Sandbox) -> Option<u64> {
    let lifecycle = &sandbox.lifecycle;
    let eligible = sandbox.status == SandboxStatus::Retiring
        && sandbox.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::RetireSandbox && lease.phase == OpExecPhase::Executing
        })
        && sandbox.runtime.is_none()
        && lifecycle.suspended_runtime.is_none()
        && lifecycle.runtime_provision.is_none()
        && lifecycle.failed_provision.is_none()
        && lifecycle.home_recovery.is_none()
        && lifecycle.home_restore.is_none()
        && lifecycle.superseded_homes.is_empty()
        && !sandbox.retirement_archive_pending()
        && sandbox.validate().is_ok();
    if !eligible {
        return None;
    }
    let home = lifecycle.home.as_ref()?;
    if home.released || !home.request.policy.is_native_vct() {
        return None;
    }
    let origin = home.receipt.as_ref()?.native_authority.as_ref()?;
    let generation = origin.claim.request.runtime_generation;
    (generation > 0
        && generation == lifecycle.runtime_generation_high_water
        && home
            .native_pool
            .as_ref()
            .is_some_and(|native| native.claim.as_ref() == Some(&origin.claim)))
    .then_some(generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
    use crate::sandbox::{AgentStopReason, SandboxHome, SandboxNativePool};
    use layer3_adapter::agent_sandbox::*;
    use layer3_adapter::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
        RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
    };

    fn native_vct_home(id: &crate::SandboxId, generation: u64) -> SandboxHome {
        let policy = HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "standard-rwo".into(),
            capacity_gib: 8,
            template_name: String::new(),
            template_generation: String::new(),
        };
        let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
        home.request.scope = Some(
            HomeVolumeScope::from_authority("native-vct-empty-v1", &["test", "default", "runtime"])
                .unwrap(),
        );
        let request = NativePoolClaimRequest {
            pool: NativePoolBinding {
                spec: NativePoolSpec {
                    cold_canary: false,
                    image: RuntimeImage {
                        uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                        labels: std::collections::BTreeMap::from([
                            (
                                RUNTIME_CONTRACT_LABEL.into(),
                                RUNTIME_CONTRACT_VERSION.into(),
                            ),
                            ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                            ("dev.chrono.cma.home-layout".into(), "2".into()),
                        ]),
                    },
                    cpu_millis: 1000,
                    memory_mib: 2048,
                    home: policy,
                },
                pod_policy: NativePoolPodPolicy {
                    runtime_class: None,
                    service_account: "runtime".into(),
                    image_pull_secrets: vec![],
                    template_network_policy: None,
                    fs_group_change_policy: None,
                },
                name: "pool".into(),
                uid: "pool-uid".into(),
                template_name: "template".into(),
                template_uid: "template-uid".into(),
                config_sha256: "a".repeat(64),
            },
            home: home.request.clone(),
            runtime_generation: generation,
        };
        let claim = NativePoolClaim {
            request: request.clone(),
            name: "claim".into(),
            uid: "claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("member".into()),
        };
        home.native_pool = Some(Box::new(SandboxNativePool {
            request,
            claim: Some(claim.clone()),
            cleanup: None,
            cleaned: false,
        }));
        home.bind(HomeVolumeReceipt {
            native_authority: Some(Box::new(NativePoolHomeOrigin::new(
                claim,
                "sandbox-uid".into(),
                "storage-uid".into(),
            ))),
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "home-member".into(),
            storage_generation: "storage-uid".into(),
        })
        .unwrap();
        home
    }

    fn restart_teardown_fixture() -> (Agent, Sandbox, AgentRuntimeLineage) {
        let mut parent = sandbox();
        let home = native_vct_home(&parent.id, 1);
        let home_identity = home.attachment().unwrap().identity().unwrap();
        parent.runtime = None;
        parent.lifecycle.home = Some(Box::new(home));
        parent.lifecycle.runtime_generation_high_water = 1;
        parent.status = SandboxStatus::Retiring;
        parent.hydrate_operation_lease(ActiveOpLease::successor(
            None,
            "retire-fixture".into(),
            MajorOpKind::RetireSandbox,
            "fixture-member".into(),
            1,
        ));
        let mut child = agent("agt_restart", "conversation", 2);
        child.status = AgentStatus::Restarting;
        child.requested_stop_reason = Some(AgentStopReason::SandboxRetired);
        let mut restart = ActiveOpLease::successor(
            None,
            "restart-fixture".into(),
            MajorOpKind::RestartAgent,
            "fixture-member".into(),
            1,
        )
        .unwrap();
        restart.phase = OpExecPhase::FencingRollback;
        child.hydrate_operation_lease(Some(restart));
        let source = AgentRuntimeLineage {
            sandbox_id: parent.id.clone(),
            generation: 1,
            home_identity,
            boot_id: "a".repeat(32),
        };
        (child, parent, source)
    }

    #[test]
    fn missing_runtime_restart_teardown_requires_exact_retiring_native_home_lineage() {
        let (child, parent, source) = restart_teardown_fixture();
        assert!(missing_runtime_restart_teardown_is_eligible(
            &child, &parent, &source
        ));

        let mut paused = parent.clone();
        paused.status = SandboxStatus::Paused;
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child, &paused, &source
        ));

        let mut suspended = parent.clone();
        let mut bound = sandbox().runtime.unwrap();
        bound.provision_generation = Some(1);
        suspended.lifecycle.suspended_runtime = Some(Box::new(bound.clone()));
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child, &suspended, &source
        ));

        let mut still_bound = parent.clone();
        still_bound.runtime = Some(bound);
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child,
            &still_bound,
            &source
        ));

        let mut legacy_home = parent.clone();
        let mut legacy = SandboxHome::reserve(
            &legacy_home.id,
            HomeVolumePolicy {
                mode: HomeVolumeMode::LegacySnapshot,
                storage_class: "fixture".into(),
                capacity_gib: 8,
                template_name: "seed".into(),
                template_generation: "gen".into(),
            },
        )
        .unwrap();
        legacy
            .bind(HomeVolumeReceipt {
                native_authority: None,
                volume_id: legacy.request.volume_id.clone(),
                request_sha256: legacy.request.computed_sha256(),
                storage_reference: "legacy-home".into(),
                storage_generation: "legacy-gen".into(),
            })
            .unwrap();
        let mut legacy_source = source.clone();
        legacy_source.home_identity = legacy.attachment().unwrap().identity().unwrap();
        legacy_home.lifecycle.home = Some(Box::new(legacy));
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child,
            &legacy_home,
            &legacy_source
        ));

        let mut wrong_generation = source.clone();
        wrong_generation.generation = 2;
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child,
            &parent,
            &wrong_generation
        ));

        let mut wrong_home = source.clone();
        wrong_home.home_identity = "wrong-home-identity".into();
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &child,
            &parent,
            &wrong_home
        ));

        let mut external_debt = child.clone();
        external_debt.work.cleanup_debt.push(
            serde_json::from_value(serde_json::json!({
                "step": "dispatch_first_message",
                "operation_id": "first",
                "request_sha256": "c".repeat(64),
            }))
            .unwrap(),
        );
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &external_debt,
            &parent,
            &source
        ));

        let mut no_lease = child.clone();
        no_lease.hydrate_operation_lease(None);
        assert!(!missing_runtime_restart_teardown_is_eligible(
            &no_lease, &parent, &source
        ));
    }
}
