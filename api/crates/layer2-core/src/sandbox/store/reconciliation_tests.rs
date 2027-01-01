use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::{agent, retained_launch_home, sandbox, NOW};
use crate::sandbox::*;
use crate::{SandboxId, SubjectId};

#[test]
fn retirement_requires_native_finality_for_pending_restart_custody() {
    let mut parent = sandbox();
    parent.status = SandboxStatus::Retiring;
    parent.hydrate_operation_lease(Some(retirement_lease(&parent)));
    let mut request = loss_request(&parent);
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let mut pending = agent("agt_restart", "conversation", 1);
        pending.status = AgentStatus::Restarting;
        let mut lease = ActiveOpLease::successor(
            None,
            "fixture-restart".into(),
            MajorOpKind::RestartAgent,
            "fixture-worker".into(),
            i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
        )
        .unwrap();
        lease.phase = phase;
        pending.hydrate_operation_lease(Some(lease));
        request.native_retirement_finality = false;
        assert_eq!(
            precheck_agent_recovery(&parent, &pending, &request).unwrap(),
            Some(SandboxRuntimeLossOutcome::NotEligible),
        );
        request.native_retirement_finality = true;
        assert_eq!(
            precheck_agent_recovery(&parent, &pending, &request).unwrap(),
            None
        );
    }
}

#[test]
fn non_native_retirement_allows_pending_restart_only_with_local_debt_and_pinned_runtime() {
    let mut parent = sandbox();
    let mut home = SandboxHome::reserve(
        &parent.id,
        layer3_adapter::HomeVolumePolicy {
            mode: layer3_adapter::HomeVolumeMode::LegacySnapshot,
            storage_class: "fixture".into(),
            capacity_gib: 8,
            template_name: "seed".into(),
            template_generation: "gen".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "legacy-home".into(),
        storage_generation: "legacy-gen".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    parent.runtime.as_mut().unwrap().provision_generation = Some(1);
    parent.lifecycle.runtime_generation_high_water = 1;
    let lease = retirement_lease(&parent);
    parent.begin_retirement(NOW.into(), lease).unwrap();
    let request = loss_request(&parent);

    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let mut pending = agent("agt_restart", "conversation", 1);
        pending.status = AgentStatus::Restarting;
        let mut lease = ActiveOpLease::successor(
            None,
            "fixture-restart".into(),
            MajorOpKind::RestartAgent,
            "fixture-worker".into(),
            i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
        )
        .unwrap();
        lease.phase = phase;
        pending.hydrate_operation_lease(Some(lease));
        pending
            .work
            .cleanup_debt
            .push(AgentCleanupDebt::open("open-2".into(), "b".repeat(64)));
        assert_eq!(
            precheck_agent_recovery(&parent, &pending, &request).unwrap(),
            None,
            "{phase:?}"
        );
        let evidence = [(pending.clone(), pending.conversation.last_seq)];
        assert!(
            matches!(
                apply_sandbox_runtime_loss(&parent, &evidence, &request).unwrap(),
                SandboxRuntimeLossApplication::Persist(_)
            ),
            "{phase:?}"
        );

        let mut external_debt = pending.clone();
        // Unsettled process closure remains an external obligation until finality is proved.
        external_debt.work.cleanup_debt.push(serde_json::from_value(serde_json::json!({
            "step": "close_process", "operation_id": "close-process", "request_sha256": "c".repeat(64),
        })).unwrap());
        assert_eq!(
            precheck_agent_recovery(&parent, &external_debt, &request).unwrap(),
            Some(SandboxRuntimeLossOutcome::NotEligible),
            "external debt refused for {phase:?}"
        );

        let mut native_parent = parent.clone();
        native_parent.runtime.as_mut().unwrap().runtime_id =
            "agent-sandbox:native:original-uid".into();
        let native_request = loss_request(&native_parent);
        assert_eq!(
            precheck_agent_recovery(&native_parent, &pending, &native_request).unwrap(),
            Some(SandboxRuntimeLossOutcome::NotEligible),
            "native runtime must keep finality mandatory for {phase:?}"
        );

        let mut vct_parent = parent.clone();
        let home = SandboxHome::reserve(
            &vct_parent.id,
            layer3_adapter::HomeVolumePolicy {
                mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
                storage_class: "standard-rwo".into(),
                capacity_gib: 8,
                template_name: String::new(),
                template_generation: String::new(),
            },
        )
        .unwrap();
        vct_parent.lifecycle.home = Some(Box::new(home));
        let vct_request = loss_request(&vct_parent);
        assert_eq!(
            precheck_agent_recovery(&vct_parent, &pending, &vct_request).unwrap(),
            Some(SandboxRuntimeLossOutcome::NotEligible),
            "native VCT home must keep finality mandatory for {phase:?}"
        );

        let mut retain_request = request.clone();
        retain_request.retain_runtime = true;
        assert_eq!(
            precheck_agent_recovery(&parent, &pending, &retain_request).unwrap(),
            Some(SandboxRuntimeLossOutcome::NotEligible),
            "retain_runtime refused for {phase:?}"
        );
    }
}

fn retirement_lease(parent: &Sandbox) -> ActiveOpLease {
    ActiveOpLease::successor(
        parent.operation_lease(),
        "fixture-retirement".into(),
        MajorOpKind::RetireSandbox,
        "fixture-worker".into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
    )
    .unwrap()
}

fn loss_request(value: &Sandbox) -> SandboxRuntimeLossRequest {
    SandboxRuntimeLossRequest {
        sandbox_id: value.id.clone(),
        expected_revision: value.revision,
        expected_lease: value.operation_lease().cloned(),
        expected_runtime: value.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: false,
        interruption_cause: Default::default(),
        observed_at: NOW.into(),
    }
}

use crate::sandbox::store::{
    apply_sandbox_runtime_loss, precheck_runtime_loss_agents, precheck_sandbox_runtime_loss,
    SandboxRuntimeLossApplication,
};

#[test]
fn loss_observation_cannot_preempt_a_different_lease_at_the_same_revision() {
    let row = sandbox();
    let mut request = loss_request(&row);
    request.expected_lease = Some(retirement_lease(&row));
    assert!(
        matches!(
            apply_sandbox_runtime_loss(&row, &[], &request),
            Ok(SandboxRuntimeLossApplication::Complete(
                SandboxRuntimeLossOutcome::Superseded
            ))
        ),
        "runtime loss must fence the lease captured before inspection"
    );
}

#[test]
fn sandbox_precheck_matches_full_application_for_every_row_refusal() {
    for case in [
        "eligible", "no_home", "request", "identity", "revision", "runtime", "status", "updated",
        "invalid",
    ] {
        let mut row = sandbox();
        if case == "eligible" {
            row.lifecycle.home = Some(Box::new(retained_launch_home(&row.id)));
            row.lifecycle.runtime_generation_high_water = 4;
            let runtime = row.runtime.as_mut().unwrap();
            runtime.provision_generation = Some(4);
            runtime.boot_id = Some("a".repeat(32));
        }
        let mut request = loss_request(&row);
        match case {
            "request" => request.expected_revision = 0,
            "identity" => request.sandbox_id = SandboxId("sbx_other".into()),
            "revision" => request.expected_revision += 1,
            "runtime" => request.expected_runtime = None,
            "status" => {
                row.status = SandboxStatus::Paused;
                row.runtime = None;
                request.expected_runtime = None;
            }
            "updated" => request.observed_at = "2000-01-01T00:00:00Z".into(),
            "invalid" => row.revision = 0,
            _ => {}
        }
        let precheck = precheck_sandbox_runtime_loss(&row, &request);
        let full = apply_sandbox_runtime_loss(&row, &[], &request);
        if case == "eligible" {
            let Ok(SandboxRuntimeLossApplication::Persist(mutation)) = &full else {
                panic!("retained home recovery must be admitted");
            };
            assert_eq!(mutation.sandbox.status, SandboxStatus::Reviving);
            assert_eq!(mutation.sandbox.lifecycle.home, row.lifecycle.home);
            assert!(mutation.sandbox.runtime.is_none());
            assert_eq!(
                mutation
                    .sandbox
                    .retained_home_recovery()
                    .unwrap()
                    .source_generation,
                4
            );
        }
        match precheck {
            Ok(Some(expected)) => assert!(
                matches!(full, Ok(SandboxRuntimeLossApplication::Complete(actual)) if actual == expected),
                "{case}"
            ),
            Ok(None) => assert!(
                matches!(full, Ok(SandboxRuntimeLossApplication::Persist(_))),
                "{case}: {full:?}"
            ),
            Err(expected) => assert!(matches!(full, Err(actual) if actual == expected), "{case}"),
        }
    }
}

#[test]
fn agent_precheck_matches_full_application_without_changing_head_error_precedence() {
    let row = sandbox();
    let request = loss_request(&row);
    for case in [
        "eligible",
        "sandbox",
        "owner",
        "revision",
        "fence",
        "duplicate",
        "timestamp",
        "updated",
    ] {
        let mut value = agent("agt_check", "conversation", 1);
        match case {
            "sandbox" => value.sandbox_id = SandboxId("sbx_other".into()),
            "owner" => value.owner = SubjectId("other".into()),
            "revision" => value.revision = 0,
            "fence" => value.work.next_fence = 0,
            "timestamp" => value.updated_at = "invalid".into(),
            "updated" => value.updated_at = "2099-01-01T00:00:00Z".into(),
            _ => {}
        }
        let mut values = vec![value];
        if case == "duplicate" {
            values.push(values[0].clone());
        }
        let precheck = precheck_runtime_loss_agents(&row, &values, &request);
        let evidence = values
            .iter()
            .map(|a| (a.clone(), a.conversation.last_seq))
            .collect::<Vec<_>>();
        let full = apply_sandbox_runtime_loss(&row, &evidence, &request);
        match precheck {
            Ok(Some(expected)) => assert!(
                matches!(full, Ok(SandboxRuntimeLossApplication::Complete(actual)) if actual == expected),
                "{case}"
            ),
            Ok(None) => assert!(
                matches!(full, Ok(SandboxRuntimeLossApplication::Persist(_))),
                "{case}: {full:?}"
            ),
            Err(expected) => assert!(matches!(full, Err(actual) if actual == expected), "{case}"),
        }
    }
    let mut newer = agent("agt_check", "conversation", 1);
    newer.updated_at = "2099-01-01T00:00:00Z".into();
    assert!(matches!(
        apply_sandbox_runtime_loss(&row, &[(newer, 99)], &request),
        Err(SandboxStoreError::SequenceConflict)
    ));
}

#[test]
fn every_stored_debt_of_an_agent_decides_whether_a_retirement_may_settle_it() {
    let debts = |effects: &[AgentEffect]| {
        let mut value = agent("agt_debts", "conversation", 1);
        value.work.cleanup_debt = (effects.iter())
            .map(|effect| AgentCleanupDebt {
                effect: *effect,
                operation_id: "operation".into(),
                request_sha256: "b".repeat(64),
            })
            .collect();
        value
    };
    use AgentEffect::*;
    assert!(retirement_debt_is_local(&debts(&[])));
    for local in [AddWorktree, MaterializeHome, OpenConversation] {
        assert!(retirement_debt_is_local(&debts(&[local])));
        for outside in [CloseProcess, RemoveHome, RemoveWorktree] {
            for effects in [[local, outside], [outside, local]] {
                assert!(!retirement_debt_is_local(&debts(&effects)), "{effects:?}");
            }
        }
    }
}
