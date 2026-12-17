use std::collections::BTreeMap;

use layer2_core::{
    sandbox::SandboxHome, warm_pool::SYSTEM_WARM_POOL_OWNER_ID, CompensationDebtKind, OutboxStatus,
    SandboxId,
};
use layer3_adapter::{
    agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
        NativePoolPodPolicy, NativePoolSpec,
    },
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope,
    RuntimeImage, RUNTIME_CONTRACT_LABEL,
};
use mongodb::bson::{doc, Bson};

use super::super::{
    row_state::{decode_payload, validate_state},
    stored_identity::verify_stored_identity,
};
use super::*;

fn sample_prepared_home(sandbox_id: &SandboxId) -> SandboxHome {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "local-path".into(),
        capacity_gib: 10,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let request = HomeVolumeRequest {
        volume_id: format!("home-{}", sandbox_id.as_str()),
        sandbox_id: sandbox_id.as_str().into(),
        policy: policy.clone(),
        scope: Some(
            HomeVolumeScope::from_authority(
                "kubernetes-pvc-v1",
                &["namespace", "default", "deployment"],
            )
            .unwrap(),
        ),
    };
    let pool = NativePoolBinding {
        spec: NativePoolSpec {
            cold_canary: false,
            generation: 1,
            image: RuntimeImage {
                uri: "example.invalid/agent@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    .into(),
                labels: BTreeMap::from([
                    (RUNTIME_CONTRACT_LABEL.into(), "4".into()),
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
        name: "pool-v1".into(),
        uid: "pool-uid-1".into(),
        template_name: "tpl-v1".into(),
        template_uid: "tpl-uid-1".into(),
        config_sha256: "b".repeat(64),
    };
    let claim = NativePoolClaim {
        request: NativePoolClaimRequest {
            pool,
            home: request.clone(),
            runtime_generation: 1,
        },
        name: "claim-v1".into(),
        uid: "claim-uid-1".into(),
        resource_version: "42".into(),
        sandbox_name: Some("asbx-old-v1".into()),
    };
    let origin = NativePoolHomeOrigin {
        claim,
        sandbox_uid: "asbx-uid-1".into(),
        pvc_uid: "pvc-uid-1".into(),
    };
    let storage_reference = origin.storage_reference().unwrap();
    let receipt = HomeVolumeReceipt {
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference,
        storage_generation: "pvc-uid-1".into(),
        native_authority: Some(Box::new(origin)),
    };
    SandboxHome {
        request,
        receipt: Some(receipt),
        native_pool: None,
        released: false,
    }
}

#[test]
fn prepared_home_debt_envelope_and_settlement_match_outbox_contract() {
    let sandbox_id = SandboxId("sbx-prepared-old-v1".into());
    let home = sample_prepared_home(&sandbox_id);

    // 1. Round-trip extraction from native_prepared_sandboxes document shape.
    let home_doc = mongodb::bson::serialize_to_document(&home).unwrap();
    let row = doc! {
        "_id": sandbox_id.as_str(),
        "kind": "reservation",
        "state": "retiring",
        "record": {
            "ownership": Bson::Null,
            "payload": { "home": home_doc },
        },
    };
    assert_eq!(prepared_home_from_doc(&row).as_ref(), Some(&home));

    // 2. Origin & PendingIntent produce exact immutable home_storage_release payload.
    let origin = prepared_home_release_origin(&sandbox_id);
    assert_eq!(origin.owner_id.as_str(), SYSTEM_WARM_POOL_OWNER_ID);
    assert_eq!(origin.op_id, "retire-prepared:sbx-prepared-old-v1");
    let intent = prepared_home_release_intent(&home).expect("native authority yields HomeTarget");
    let PendingIntent::HomeStorageRelease(ref target) = intent else {
        panic!("expected HomeStorageRelease intent");
    };
    assert_eq!(target.allocation_id, "asbx-old-v1");
    assert_eq!(target.allocation_uid, "asbx-uid-1");
    assert_eq!(
        target.receipt.as_ref().unwrap().storage_reference,
        "home-asbx-old-v1"
    );

    let (kind, payload) = intent.immutable_payload(&origin).unwrap();
    assert_eq!(kind, CompensationDebtKind::HomeStorageRelease);
    let mut envelope = origin.envelope(kind).unwrap();
    let debt_key = envelope.get_str("_id").unwrap().to_owned();
    assert_eq!(debt_key, origin.debt_key(kind));
    envelope.insert("payload", payload);
    envelope.insert("source_guard", Bson::Null);

    // 3. Pending row passes OutboxDebtStore identity, state, and payload validation.
    let mut pending = envelope.clone();
    pending.extend(doc! {
        "status": OutboxStatus::Pending.as_str(),
        "created_at_ms": 1_700_000_000_000_i64,
        "next_attempt_at_ms": 1_700_000_000_000_i64,
        "pending_activated_at_ms": 1_700_000_000_000_i64,
        "attempts": 0_i64,
    });
    assert!(same_identity(&pending, &envelope));
    verify_stored_identity(&pending).unwrap();
    validate_state(&pending, kind, Some(&origin)).unwrap();
    let decoded = decode_payload(&pending, kind, Some(&origin)).unwrap();
    assert_eq!(decoded, DebtPayload::Home(target.clone()));

    // 4. Settled row with settlement evidence passes full outbox validation & matches 8.1-6 schema.
    let evidence_id = settlement_evidence(&debt_key, target).unwrap();
    let mut settled = pending.clone();
    settled.insert("status", OutboxStatus::Settled.as_str());
    settled.insert(
        "settlement",
        doc! { "at_ms": 1_700_000_001_234_i64, "evidence_id": &evidence_id },
    );
    assert!(same_identity(&settled, &envelope));
    verify_stored_identity(&settled).unwrap();
    validate_state(&settled, kind, Some(&origin)).unwrap();
    let decoded_settled = decode_payload(&settled, kind, Some(&origin)).unwrap();
    assert_eq!(decoded_settled, DebtPayload::Home(target.clone()));
    let settlement = settled.get_document("settlement").unwrap();
    assert_eq!(settlement.get_i64("at_ms").unwrap(), 1_700_000_001_234_i64);
    assert_eq!(settlement.get_str("evidence_id").unwrap(), evidence_id);
}
