//! Literal and retained behavior cases for the actual reporting Binding type.
use super::diagnostic_store_plan::{
    diagnostic_binding, diagnostic_continuity, diagnostic_infrastructure,
};
use crate::sandbox_metrics::{Binding, BindingKind, Infrastructure, ProofStatus};

fn binding() -> Binding {
    Binding {
        id: "binding".into(),
        schema_version: 1,
        revision: 7,
        deployment: "deployment".into(),
        cluster: "cluster".into(),
        namespace: "namespace".into(),
        native_sandbox_uid: "native".into(),
        claim_uid: "claim".into(),
        sandbox_id: "sandbox".into(),
        owner_subject: "owner".into(),
        pod_name: Some("pod-name".into()),
        pod_uid: Some("pod-uid".into()),
        runtime_container_id: Some("runtime".into()),
        restart_count: Some(2),
        runtime_generation: Some(4),
        volume_name: "volume-name".into(),
        volume_uid: "volume-uid".into(),
        kind: BindingKind::Compute,
        cpu_limit_cores: Some(0.25),
        memory_limit_bytes: Some(1024.),
        valid_from: 100,
        valid_until: Some(295),
        observed_at: 120,
        proof_version: 3,
        proof_status: ProofStatus::Verified,
    }
}

#[test]
fn diagnostic_projection_is_the_complete_retained_binding() {
    let b = binding();
    let projected = diagnostic_binding(&b);
    assert_eq!(projected.id, "binding");
    assert_eq!(projected.deployment, "deployment");
    assert_eq!(projected.cluster, "cluster");
    assert_eq!(projected.namespace, "namespace");
    assert_eq!(projected.native_sandbox_uid, "native");
    assert_eq!(projected.claim_uid, "claim");
    assert_eq!(projected.sandbox_id, "sandbox");
    assert_eq!(projected.owner_subject, "owner");
    assert_eq!(projected.pod_name.map(String::as_str), Some("pod-name"));
    assert_eq!(projected.pod_uid.map(String::as_str), Some("pod-uid"));
    assert_eq!(
        projected.runtime_container_id.map(String::as_str),
        Some("runtime")
    );
    assert_eq!(projected.restart_count, Some(2));
    assert_eq!(projected.runtime_generation, Some(4));
    assert_eq!(projected.volume_name, "volume-name");
    assert_eq!(projected.volume_uid, "volume-uid");
    assert!(projected.compute);
    assert_eq!(projected.cpu_limit, Some(0.25_f64.to_bits()));
    assert_eq!(projected.memory_limit, Some(1024.0_f64.to_bits()));
    assert_eq!(projected.schema_version, 1);
    assert_eq!(projected.revision, 7);
    assert_eq!(projected.valid_until, Some(295));
    assert_eq!(projected.proof_version, 3);
    assert!(projected.verified);
    assert_eq!(projected.valid_from, 100);
    assert_eq!(projected.observed_at, 120);
}

#[test]
fn diagnostic_continuity_compares_all_actual_binding_fields() {
    let retained = binding();
    let mut candidate = retained.clone();
    candidate.valid_from = 150;
    candidate.observed_at = 180;
    let variants: Vec<Box<dyn Fn(&mut Binding)>> = vec![
        Box::new(|v| v.id.push('x')),
        Box::new(|v| v.schema_version += 1),
        Box::new(|v| v.revision += 1),
        Box::new(|v| v.deployment.push('x')),
        Box::new(|v| v.cluster.push('x')),
        Box::new(|v| v.namespace.push('x')),
        Box::new(|v| v.native_sandbox_uid.push('x')),
        Box::new(|v| v.claim_uid.push('x')),
        Box::new(|v| v.sandbox_id.push('x')),
        Box::new(|v| v.owner_subject.push('x')),
        Box::new(|v| v.pod_name = None),
        Box::new(|v| v.pod_uid = None),
        Box::new(|v| v.runtime_container_id = None),
        Box::new(|v| v.restart_count = None),
        Box::new(|v| v.runtime_generation = None),
        Box::new(|v| v.volume_name.push('x')),
        Box::new(|v| v.volume_uid.push('x')),
        Box::new(|v| v.kind = BindingKind::Home),
        Box::new(|v| v.cpu_limit_cores = Some(0.5)),
        Box::new(|v| v.memory_limit_bytes = None),
        Box::new(|v| v.valid_until = None),
        Box::new(|v| v.proof_version += 1),
        Box::new(|v| v.proof_status = ProofStatus::Unattributed),
    ];

    let mut same = candidate.clone();
    diagnostic_continuity(Some(&retained), &mut same);
    assert_eq!(same.valid_from, 100);
    for modify in variants {
        let mut changed = candidate.clone();
        modify(&mut changed);
        diagnostic_continuity(Some(&retained), &mut changed);
        assert_eq!(changed.valid_from, 150);
    }
}

#[test]
fn diagnostic_infrastructure_retains_payload_and_marks_only_stale_state() {
    let sample = Infrastructure {
        state: "ok".into(),
        unproven_count: 2,
        unassigned_pool: [Some(0.5), None, Some(1.)],
        unattributed: [None, Some(10.), None],
        observed_at: Some(100),
    };
    let absent = diagnostic_infrastructure(None, 200);
    assert_eq!(absent.state, "source_unavailable");
    assert_eq!(absent.unproven_count, 0);
    assert_eq!(absent.unassigned_pool, [None, None, None]);
    assert_eq!(absent.unattributed, [None, None, None]);
    assert_eq!(absent.observed_at, None);
    let fresh = diagnostic_infrastructure(Some(sample.clone()), 190);
    assert_eq!(fresh.state, "ok");
    let stale = diagnostic_infrastructure(Some(sample), 191);
    assert_eq!(stale.state, "stale");
    assert_eq!(stale.unproven_count, 2);
    assert_eq!(stale.unassigned_pool, [Some(0.5), None, Some(1.)]);
    assert_eq!(stale.unattributed, [None, Some(10.), None]);
    assert_eq!(stale.observed_at, Some(100));
}
