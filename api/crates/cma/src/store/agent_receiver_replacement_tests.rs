use super::*;
use crate::sandbox::native_retire::original_native_runtime_id;
use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget;

#[test]
fn stored_guidance_keeps_the_names_when_url_parsing_would_strip_a_control() {
    use crate::store::work_schema::key_access::guidance;
    let lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "test-member".into(),
        0,
    )
    .unwrap();
    let read = |raw: &str| {
        let row = doc! { "op_key_access": {
            "op_id": &lease.op_id, "origin": lease.originating_fence().to_string(),
            "state": "missing", "services": ["model"], "consent_url": raw,
        }};
        guidance(&lease, &row)
    };
    let link = "https://issuer.example.test/oauth-consent?app=client&service=model";
    let tab = format!("\t{link}");
    let space = format!(" {link}");
    assert_eq!(url::Url::parse(&tab).unwrap().as_str(), link);
    assert_eq!(read(&tab), Some((vec!["model".to_owned()], None)));
    assert_eq!(
        read(&space),
        Some((vec!["model".to_owned()], Some(space.clone())))
    );

    let ordered = format!("{link}&service=repo");
    let reversed =
        "https://issuer.example.test/oauth-consent?app=client&service=repo&service=model";
    for (raw, expected) in [(ordered.as_str(), Some(ordered.clone())), (reversed, None)] {
        let row = doc! { "op_key_access": {
            "op_id": &lease.op_id, "origin": lease.originating_fence().to_string(),
            "state": "missing", "services": ["model", "repo"], "consent_url": raw,
        }};
        assert_eq!(
            guidance(&lease, &row),
            Some((vec!["model".to_owned(), "repo".to_owned()], expected))
        );
    }
}

#[test]
fn stored_guidance_requires_nonempty_strictly_ordered_names() {
    use crate::store::work_schema::key_access::guidance;
    let lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "test-member".into(),
        0,
    )
    .unwrap();
    for names in [
        vec![],
        vec!["a"],
        vec!["a", "aa", "é"],
        vec!["a", "b", "b"],
        vec!["a", "z", "é", "b"],
        vec![" ", "a"],
        vec!["a", "b\n"],
    ] {
        let row = doc! { "op_key_access": {
            "op_id": &lease.op_id, "origin": lease.originating_fence().to_string(),
            "state": "missing", "services": names.clone(),
        }};
        let valid = !names.is_empty()
            && names.windows(2).all(|pair| pair[0] < pair[1])
            && names
                .iter()
                .all(|n| !n.trim().is_empty() && !n.chars().any(char::is_control));
        let expected = valid.then(|| (names.into_iter().map(str::to_owned).collect(), None));
        assert_eq!(guidance(&lease, &row), expected);
    }
}

#[test]
fn rolled_back_revive_uses_the_proven_stopped_generation_for_the_same_receiver() {
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::SandboxHomeRecovery;

    let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    parent.status = SandboxStatus::Paused;
    let mut stopped = parent.runtime.take().unwrap();
    let runtime = RuntimeHandle::new(&stopped.runtime_id);
    stopped.provision_generation = Some(4);
    stopped.boot_id = None;
    let mut row = doc! {
        "runtime_image": &stopped.runtime_version,
        "op_committed_phase": "fencing_rollback",
        "op_rollback_cause": "deadline",
        "op_revive_rollback_sha256": "d".repeat(64),
        "op_terminal_result": { "op_fence": 1_i64, "sha256": "e".repeat(64) },
    };
    parent.lifecycle.suspended_runtime = Some(Box::new(stopped));
    parent.lifecycle.runtime_generation_high_water = 4;
    let volume = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: volume.identity().unwrap(),
        source_generation: 4,
        resume_pause: None,
    }));
    let mut lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "test-member".into(),
        0,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(lease));
    assert_eq!(committed_generation(&row, &parent, &runtime), Some(4));
    fn observed(
        parent: &Sandbox,
        row: &Document,
    ) -> Option<layer2_core::sandbox::SandboxLifecycleResult> {
        let mut parent = parent.clone();
        let mut row = row.clone();
        row.insert(
            "op_lease",
            bson::serialize_to_document(parent.operation_lease().unwrap()).unwrap(),
        );
        crate::store::work_schema::hydrate_sandbox_operation(&mut parent, &row).unwrap();
        layer2_core::sandbox::SandboxLifecycleResult::observe(
            &parent,
            None,
            std::time::SystemTime::now(),
            false,
        )
    }
    for (cause, code) in [
        ("deadline", "sandbox_revive_timeout"),
        ("effect_refused", "runtime_unavailable"),
    ] {
        row.insert("op_rollback_cause", cause);
        let result = observed(&parent, &row)
            .expect("committed Revive rollback must identify its terminal outcome");
        assert_eq!(result.code, Some(code));
        assert_eq!(result.operation_id.as_deref(), Some("revive"));
        assert_eq!(
            result.state,
            layer2_core::sandbox::SandboxLifecycleResultState::Failed
        );
        assert!(!result.continuing);
        assert_eq!(result.retry_after_seconds, None);
    }
    row.insert("op_rollback_cause", "deadline");
    let mut step = doc! {"op_id":"revive","origin":"1","state":"waiting"};
    row.insert("op_key_access", &step);
    let timeout = observed(&parent, &row).unwrap();
    assert_eq!(timeout.code, Some("sandbox_revive_access_timeout"));
    assert!(timeout.detail.unwrap().contains("still paused"));
    for (field, value) in [
        ("op_id", "other"),
        ("origin", "2"),
        ("state", "reserved"),
        ("state", "offered"),
    ] {
        let mut stale = step.clone();
        stale.insert(field, value);
        row.insert("op_key_access", stale);
        assert_eq!(
            observed(&parent, &row).unwrap().code,
            Some("sandbox_revive_timeout")
        );
    }
    let link = "https://issuer.example.test/oauth-consent?app=client&service=model";
    step.extend(doc! {"state":"missing","services":["model"],"consent_url":link});
    row.insert("op_key_access", &step);
    for cause in ["effect_refused", "deadline"] {
        row.insert("op_rollback_cause", cause);
        let refusal = observed(&parent, &row).unwrap();
        assert_eq!(refusal.code, Some("service_not_allowed"));
        assert_eq!(refusal.services.unwrap(), ["model"]);
        assert_eq!(refusal.consent_url.as_deref(), Some(link));
        assert!(refusal.detail.unwrap().contains("model"));
    }
    for invalid in [
        "http://issuer.example.test/oauth-consent?app=client&service=model",
        "https://person@issuer.example.test/oauth-consent?app=client&service=model",
        "https://issuer.example.test/oauth-consent?app=client&service=other",
    ] {
        step.insert("consent_url", invalid);
        row.insert("op_key_access", &step);
        assert!(observed(&parent, &row).unwrap().consent_url.is_none());
    }
    for field in [
        "op_terminal_result",
        "op_revive_rollback_sha256",
        "op_committed_phase",
        "op_rollback_cause",
    ] {
        let mut incomplete = row.clone();
        incomplete.remove(field);
        assert!(observed(&parent, &incomplete).is_none(), "{field}");
    }
    let mut automatic = parent.clone();
    automatic.lifecycle.op_lease.as_mut().unwrap().op_id =
        parent.runtime_loss_operation_id(parent.revision);
    assert!(observed(&automatic, &row).is_none());
    let different = RuntimeHandle::new("another-member");
    assert_eq!(committed_generation(&row, &parent, &different), None);
    for key in [
        "runtime_image",
        "op_committed_phase",
        "op_rollback_cause",
        "op_revive_rollback_sha256",
        "op_terminal_result",
    ] {
        let mut missing = row.clone();
        missing.remove(key);
        assert_eq!(
            committed_generation(&missing, &parent, &runtime),
            None,
            "{key}"
        );
    }
    parent
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .source_generation = 3;
    assert_eq!(committed_generation(&row, &parent, &runtime), None);
    parent
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .source_generation = 4;
    row.get_document_mut("op_terminal_result")
        .unwrap()
        .insert("op_fence", 2_i64);
    assert_eq!(committed_generation(&row, &parent, &runtime), None);
    assert!(observed(&parent, &row).is_none());
}

#[test]
fn image_update_retirement_requires_the_exact_committed_replacement() {
    let mut parent = sandbox("sbx_receiver_replacement");
    parent.status = SandboxStatus::Active;
    let home = native_home(&parent.id);
    let runtime = original_native_runtime_id(&home).unwrap();
    let original = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: runtime.clone(),
        runtime_version: "source-image".into(),
        provision_generation: Some(2),
        bound_at: parent.created_at.clone(),
    };
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_version: "target-image".into(),
        provision_generation: Some(3),
        ..original.clone()
    });
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 3;
    let update = ActiveOpLease::successor(
        None,
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "test-member".into(),
        0,
    )
    .unwrap();
    let retire = ActiveOpLease::successor(
        Some(&update),
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "test-member".into(),
        0,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(update.clone()));
    let target = ImageUpdateTarget {
        request_id: "fixture-update-request".into(),
        operation_id: update.op_id.clone(),
        origin_fence: update.originating_fence(),
        target_image: "target-image".into(),
        original,
        generation: 3,
    };
    let mut row = doc! {
        "op_image_update_target": bson::serialize_to_document(&target).unwrap(),
        "op_committed_phase": "executing",
        "op_terminal_result": { "op_fence": 1_i64, "sha256": "c".repeat(64) },
        "op_image_update_result": {
            "request_id": &target.request_id, "operation_id": &update.op_id,
            "origin_fence": 1_i64, "write_fence": 1_i64, "generation": 3_i64,
            "runtime_id": &runtime, "boot_id": "b".repeat(32),
            "actual_image": "target-image", "target_image": "target-image",
            "original_image": "source-image", "rollback": false, "receipt_sha256": "d".repeat(64),
        },
    };
    let (original, ReceiverReplacement::ImageUpdate(successor)) =
        committed_replacement(&row, &parent, &update).unwrap()
    else {
        panic!("expected an Image Update receiver replacement");
    };
    assert_eq!(original.provision_generation, Some(2));
    assert_eq!(successor.generation, 3);
    assert_eq!(successor.boot_id, "b".repeat(32));
    let runtime = RuntimeHandle::new(&original.runtime_id);
    for captured in [1, 2] {
        assert!(matches!(
            retirement::receiver_replacement(&row, &parent, &runtime, captured),
            Some(ReceiverReplacement::ImageUpdate(identity)) if identity == successor
        ));
    }
    for ineligible in [0, 3, 4] {
        assert!(retirement::receiver_replacement(&row, &parent, &runtime, ineligible).is_none());
    }
    let mut rollback = row.clone();
    rollback
        .get_document_mut("op_image_update_result")
        .unwrap()
        .insert("rollback", true);
    assert!(retirement::receiver_replacement(&rollback, &parent, &runtime, 1).is_none());
    let proof = RetirementReplacement::capture(&row, &parent, &retire).unwrap();
    assert_eq!(proof.predecessor, update);
    assert_eq!(proof.retire_fence, retire.op_fence);
    row.get_document_mut("op_image_update_result")
        .unwrap()
        .insert("boot_id", "e".repeat(32));
    assert!(RetirementReplacement::capture(&row, &parent, &retire).is_none());
}
