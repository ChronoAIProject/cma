use crate::diagnostic_freshness::{infrastructure_read, option_binary64_equal, InfrastructureRead};

#[test]
fn diagnostic_observations_keep_the_exact_freshness_boundary() {
    assert!(matches!(
        infrastructure_read(None, 100),
        InfrastructureRead::Unavailable
    ));
    assert!(matches!(
        infrastructure_read(Some(None), 100),
        InfrastructureRead::Stale
    ));
    assert!(matches!(
        infrastructure_read(Some(Some(10)), 100),
        InfrastructureRead::Retain
    ));
    assert!(matches!(
        infrastructure_read(Some(Some(9)), 100),
        InfrastructureRead::Stale
    ));
    assert!(matches!(
        infrastructure_read(Some(Some(101)), 100),
        InfrastructureRead::Retain
    ));
}

#[test]
fn diagnostic_optional_fields_follow_numeric_equality() {
    let values = [
        None,
        Some(0.0),
        Some(-0.0),
        Some(1.0),
        Some(-1.0),
        Some(f64::MIN_POSITIVE),
        Some(f64::from_bits(1)),
        Some(f64::MAX),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(f64::NAN),
        Some(f64::from_bits(0x7ff0_0000_0000_0001)),
        Some(f64::from_bits(0xfff8_0000_0000_0001)),
    ];
    for left in values {
        for right in values {
            assert_eq!(
                option_binary64_equal(left.map(f64::to_bits), right.map(f64::to_bits)),
                left == right
            );
        }
    }
}

#[test]
fn diagnostic_page_and_storage_boundaries() {
    use crate::diagnostic_bindings_rules::*;
    assert!(diagnostic_batch_allowed(200));
    assert!(!diagnostic_batch_allowed(201));

    let key = "cluster:namespace:pvc:fixture".to_owned();
    let other = "cluster:namespace:pvc:other".to_owned();
    assert!(diagnostic_assignment_clear(&[], &key));
    assert!(diagnostic_assignment_clear(
        std::slice::from_ref(&other),
        &key
    ));
    assert!(!diagnostic_assignment_clear(&[other, key.clone()], &key));

    assert_eq!(diagnostic_revision(0), 0);
    assert_eq!(diagnostic_revision(i64::MAX as u64), i64::MAX);
    assert_eq!(diagnostic_revision(i64::MAX as u64 + 1), i64::MIN);
    assert_eq!(diagnostic_revision(u64::MAX), -1);
    let at_zero = diagnostic_expiry(0);
    assert_eq!(at_zero.millis, 86_400_000);
    assert!(!at_zero.add_overflow && !at_zero.multiply_overflow);
    let last = diagnostic_expiry(u64::MAX / 1000 - 86_400);
    assert_eq!(last.millis, -616);
    assert!(!last.add_overflow && !last.multiply_overflow);
    let wrapped = diagnostic_expiry(u64::MAX / 1000 - 86_399);
    assert_eq!(wrapped.millis, 384);
    assert!(!wrapped.add_overflow && wrapped.multiply_overflow);
    let addition = diagnostic_expiry(u64::MAX);
    assert_eq!(addition.millis, 86_399_000);
    assert!(addition.add_overflow && !addition.multiply_overflow);
}

#[test]
fn diagnostic_continuity_preserves_only_exact_recent_records() {
    use crate::diagnostic_identity::{diagnostic_start, DiagnosticBinding};

    let uid = "fixture".to_owned();
    let other_uid = "replacement".to_owned();
    let sample = |at, observed| DiagnosticBinding {
        id: &uid,
        deployment: &uid,
        cluster: &uid,
        namespace: &uid,
        native_sandbox_uid: &uid,
        claim_uid: &uid,
        sandbox_id: &uid,
        owner_subject: &uid,
        pod_name: Some(&uid),
        pod_uid: Some(&uid),
        runtime_container_id: Some(&uid),
        restart_count: Some(0),
        runtime_generation: Some(1),
        volume_name: &uid,
        volume_uid: &uid,
        compute: true,
        cpu_limit: Some(0.0_f64.to_bits()),
        memory_limit: None,
        schema_version: 1,
        revision: 1,
        valid_until: None,
        proof_version: 1,
        verified: true,
        valid_from: at,
        observed_at: observed,
    };

    let retained = sample(10, 50);
    assert_eq!(diagnostic_start(None, &sample(60, 60)), 60);
    assert_eq!(diagnostic_start(Some(&retained), &sample(140, 140)), 10);
    assert_eq!(diagnostic_start(Some(&retained), &sample(141, 141)), 141);
    assert_eq!(diagnostic_start(Some(&retained), &sample(30, 40)), 10);

    let mut changed = sample(60, 60);
    changed.runtime_container_id = Some(&other_uid);
    assert_eq!(diagnostic_start(Some(&retained), &changed), 60);
    changed = sample(60, 60);
    changed.owner_subject = &other_uid;
    assert_eq!(diagnostic_start(Some(&retained), &changed), 60);
    changed = sample(60, 60);
    changed.cpu_limit = Some((-0.0_f64).to_bits());
    assert_eq!(diagnostic_start(Some(&retained), &changed), 10);
    changed.cpu_limit = Some(f64::NAN.to_bits());
    assert_eq!(diagnostic_start(Some(&retained), &changed), 60);
}

#[test]
fn diagnostic_collection_keys_keep_original_names() {
    use crate::diagnostic_keys::{diagnostic_key, physical_binding_key};
    let compute = physical_binding_key("cluster", "ns", true, Some("pod"), "volume", "pvc");
    assert_eq!(compute, "cluster:ns:pod:pod");
    let missing = physical_binding_key("cluster", "ns", true, None, "volume", "pvc");
    assert_eq!(missing, "cluster:ns:pod:");
    let home = physical_binding_key("cluster", "ns", false, Some("pod"), "volume", "pvc");
    assert_eq!(home, "cluster:ns:pvc:volume");
    assert_eq!(diagnostic_key(&home), "diagnostic:cluster:ns:pvc:volume");
}

#[test]
fn diagnostic_optional_binding_parts_keep_their_presence() {
    use crate::diagnostic_identity::{
        same_optional_number, same_optional_restart, same_optional_text,
    };
    let first = "fixture".to_owned();
    let second = "fixture".to_owned();
    assert!(same_optional_text(Some(&first), Some(&second)));
    assert!(!same_optional_text(Some(&first), None));
    assert!(same_optional_number(Some(1), Some(1)));
    assert!(!same_optional_number(Some(0), None));
    assert!(same_optional_restart(Some(-1), Some(-1)));
    assert!(!same_optional_restart(Some(0), None));
}
