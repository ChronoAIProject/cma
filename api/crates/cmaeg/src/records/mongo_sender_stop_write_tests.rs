use super::*;
use cma_resource_execution_protocol::{
    sender::{SenderClosingV1, SenderStopReceiptV1, SenderStopRequestV1},
    Digest, Generation, OpaqueId, ProtocolError,
};
use cmaeg_core::seal::MasterKeyRing;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn exercise_writes(
    a: &SenderStopRecords,
    b: &SenderStopRecords,
    writes: &AtomicUsize,
) {
    let receipt = receipt();
    let request = &receipt.request;
    let keys = crate::ingress::routing_plan::fixture::keys();
    let admitted = AdmittedSenderStop::verify(request, request, &request.sender).unwrap();
    let mut restarted = request.clone();
    restarted.sender.boot = OpaqueId::new("replacement").unwrap();
    assert!(matches!(
        AdmittedSenderStop::verify(request, request, &restarted.sender),
        Err(SenderStopWriteError::Invalid(
            ProtocolError::AudienceMismatch
        ))
    ));
    let replacement =
        AdmittedSenderStop::verify(&restarted, &restarted, &restarted.sender).unwrap();
    let verified = verified_barrier(&receipt);
    let stop = SenderStopWrite::Receipt {
        receipt: &receipt,
        barrier: verified,
    };

    assert_eq!(
        a.write(&keys, &admitted, stop).await,
        Err(SenderStopWriteError::MissingPredecessor)
    );
    let (left, right) = tokio::try_join!(
        a.write(&keys, &admitted, SenderStopWrite::Request),
        b.write(&keys, &admitted, SenderStopWrite::Request),
    )
    .unwrap();
    assert_eq!(left, right);
    assert_eq!(left.request(), request);
    assert_eq!(
        b.write(&keys, &replacement, SenderStopWrite::Request).await,
        Err(SenderStopWriteError::Conflict)
    );
    barrier_rejects_unproven_sequence_and_effect_journal_before_write(
        b, &keys, &admitted, &receipt, writes,
    )
    .await;
    let barrier = SenderStopWrite::Barrier(verified);
    let (left, right) = tokio::try_join!(
        a.write(&keys, &admitted, barrier),
        b.write(&keys, &admitted, barrier),
    )
    .unwrap();
    assert_eq!(left, right);
    let mut mismatched = receipt.clone();
    mismatched.barrier_sequence = Generation::new(8).unwrap();
    let wrong_stop = SenderStopWrite::Receipt {
        receipt: &mismatched,
        barrier: verified,
    };
    assert!(matches!(
        a.write(&keys, &admitted, wrong_stop).await,
        Err(SenderStopWriteError::Invalid(
            ProtocolError::EvidenceMismatch
        ))
    ));
    let (left, right) = tokio::try_join!(
        a.write(&keys, &admitted, stop),
        b.write(&keys, &admitted, stop),
    )
    .unwrap();
    assert_eq!(left, right);
    assert_eq!(left.receipt(), Some(&receipt));
    let recovery = SenderStopRecovery::verify(
        request,
        &restarted.sender,
        Some(SenderStopReadGrant {
            original_request: request,
            reader: &restarted.sender,
        }),
    )
    .unwrap();
    let before_recovery = writes.load(Ordering::Relaxed);
    let retained = b
        .recover(&keys, &recovery, SenderStopWrite::Request)
        .await
        .unwrap();
    assert_eq!(retained.request(), request);
    assert_eq!(retained.receipt(), Some(&receipt));
    assert_eq!(
        b.recover(&keys, &recovery, stop)
            .await
            .unwrap()
            .receipt()
            .unwrap()
            .effects
            .unresolved_count,
        1
    );
    assert_eq!(
        a.recover(&keys, &recovery, wrong_stop).await,
        Err(SenderStopWriteError::Conflict)
    );
    assert_eq!(
        b.recover(&other_keys(), &recovery, stop).await,
        Err(SenderStopWriteError::PendingEvidence)
    );
    assert_eq!(writes.load(Ordering::Relaxed), before_recovery);
    let raw = b
        .load(request.original_key().unwrap().as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.stage, SenderStopStage::ReceiptRecorded);
    assert_eq!(raw.revision, 3);
}

async fn barrier_rejects_unproven_sequence_and_effect_journal_before_write(
    records: &SenderStopRecords,
    keys: &MasterKeyRing,
    admitted: &AdmittedSenderStop<'_>,
    receipt: &SenderStopReceiptV1,
    writes: &AtomicUsize,
) {
    let request = &receipt.request;
    let different_operation = different_operation(request);
    assert_eq!(different_operation.original_key(), request.original_key());
    let mut bad_digest = receipt.effects.clone();
    bad_digest.digest = Digest::new(&"e".repeat(64)).unwrap();
    let mut bad_high_water = receipt.effects.clone();
    bad_high_water.high_water += 1;
    let mut bad_count = receipt.effects.clone();
    bad_count.unresolved_count = 0;
    let sequence = receipt.barrier_sequence;
    let effects = &receipt.effects;
    let before = writes.load(Ordering::Relaxed);
    for (claimed_request, claimed_sequence, claimed_effects) in [
        (request, sequence.successor().unwrap(), effects),
        (request, sequence, &bad_digest),
        (request, sequence, &bad_high_water),
        (request, sequence, &bad_count),
        (&different_operation, sequence, effects),
    ] {
        let barrier = VerifiedBarrier::verify(
            claimed_request,
            claimed_sequence,
            claimed_effects,
            OriginalSenderStopBarrier {
                request,
                sequence,
                effects,
            },
        );
        assert!(matches!(
            barrier,
            Err(SenderStopWriteError::Invalid(
                ProtocolError::EvidenceMismatch
            ))
        ));
    }
    let mut other_receipt = receipt.clone();
    other_receipt.request = different_operation;
    assert_eq!(
        records
            .write(
                keys,
                admitted,
                SenderStopWrite::Barrier(verified_barrier(&other_receipt)),
            )
            .await,
        Err(SenderStopWriteError::Invalid(
            ProtocolError::EvidenceMismatch
        ))
    );
    let retained = records
        .load(request.original_key().unwrap().as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.stage, SenderStopStage::Requested);
    assert_eq!(retained.revision, 1);
    assert_eq!(writes.load(Ordering::Relaxed), before);
}

#[test]
fn recovery_requires_current_authority_for_the_exact_original_operation() {
    let receipt = receipt();
    let request = &receipt.request;
    let mut current = request.sender.clone();
    current.boot = OpaqueId::new("replacement").unwrap();
    let grant = || SenderStopReadGrant {
        original_request: request,
        reader: &current,
    };
    assert!(matches!(
        SenderStopRecovery::verify(request, &current, None),
        Err(SenderStopWriteError::Invalid(
            ProtocolError::AudienceMismatch
        ))
    ));
    assert!(matches!(
        SenderStopRecovery::verify(request, &request.sender, Some(grant())),
        Err(SenderStopWriteError::Invalid(
            ProtocolError::AudienceMismatch
        ))
    ));
    let wrong = different_operation(request);
    assert_eq!(wrong.original_key(), request.original_key());
    assert!(matches!(
        SenderStopRecovery::verify(&wrong, &current, Some(grant())),
        Err(SenderStopWriteError::Invalid(
            ProtocolError::EvidenceMismatch
        ))
    ));
    assert!(matches!(
        AdmittedSenderStop::verify(request, request, &current),
        Err(SenderStopWriteError::Invalid(
            ProtocolError::AudienceMismatch
        ))
    ));
    assert!(SenderStopRecovery::verify(request, &current, Some(grant())).is_ok());
}

fn different_operation(request: &SenderStopRequestV1) -> SenderStopRequestV1 {
    let mut request = request.clone();
    let SenderClosingV1::Channel { operation_id, .. } = &mut request.closing else {
        panic!("expected channel fixture");
    };
    *operation_id = Digest::new(&"d".repeat(64)).unwrap();
    request
}

fn verified_barrier(receipt: &SenderStopReceiptV1) -> VerifiedBarrier<'_> {
    VerifiedBarrier::verify(
        &receipt.request,
        receipt.barrier_sequence,
        &receipt.effects,
        OriginalSenderStopBarrier {
            request: &receipt.request,
            sequence: receipt.barrier_sequence,
            effects: &receipt.effects,
        },
    )
    .unwrap()
}

fn other_keys() -> MasterKeyRing {
    use base64::{engine::general_purpose::STANDARD, Engine};
    MasterKeyRing::parse(&format!("99:{}", STANDARD.encode([8_u8; 32]))).unwrap()
}

pub(super) async fn recover_lost_write_acknowledgements(
    a: &SenderStopRecords,
    b: &SenderStopRecords,
    db: &Database,
) {
    let mut receipt = receipt();
    receipt.request.registration = Digest::new(&"c".repeat(64)).unwrap();
    let request = &receipt.request;
    let admitted = AdmittedSenderStop::verify(request, request, &request.sender).unwrap();
    let recovery = SenderStopRecovery::verify(
        request,
        &request.sender,
        Some(SenderStopReadGrant {
            original_request: request,
            reader: &request.sender,
        }),
    )
    .unwrap();
    let keys = crate::ingress::routing_plan::fixture::keys();
    let admin = db.client().database("admin");
    let barrier = verified_barrier(&receipt);
    for (command, intent, revision) in [
        ("insert", SenderStopWrite::Request, 1),
        ("update", SenderStopWrite::Barrier(barrier), 2),
        (
            "update",
            SenderStopWrite::Receipt {
                receipt: &receipt,
                barrier,
            },
            3,
        ),
    ] {
        let armed = admin.run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":1},
            "data":{
                "appName":format!("{}-first",db.name()), "failCommands":[command],
                "writeConcernError":{"code":64,"errmsg":"synthetic sender evidence acknowledgement lost"},
            }
        }).await.unwrap();
        let reported = a.write(&keys, &admitted, intent).await;
        let settled = admin
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off",
            })
            .await
            .unwrap();
        assert_eq!(
            settled.get_i32("count").unwrap(),
            armed.get_i32("count").unwrap() + 1
        );
        let raw = b
            .load(request.original_key().unwrap().as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raw.revision, revision);
        assert_eq!(
            b.recover(&keys, &recovery, intent).await.unwrap(),
            reported.unwrap()
        );
    }
}

fn receipt() -> SenderStopReceiptV1 {
    let digest = "a".repeat(64);
    let channel = json!({
        "issuer":digest,"record_incarnation":digest,"owner_kind":"person","owner_subject":digest,"generation":1,
    });
    serde_json::from_value(json!({
        "protocol":1,
        "request":{
            "protocol":1,"registration":digest,
            "sender":{"instance":"gateway","incarnation":digest,"boot":"original"},
            "closing":{"kind":"channel","operation_id":digest,"authority":channel,"watermark":2},
            "channel":channel,"basis":{"kind":"owner"},
            "source_consumer":digest,"custody":digest,"origin":digest,"credential_config":digest,
            "target":digest,"effect_id":"effect","request_digest":digest,
        },
        "durable_watermark":2,"barrier_sequence":3,"stop_sequence":5,"submitters_closed":true,
        "effects":{"high_water":1,"digest":digest,"unresolved_count":1},
    }))
    .unwrap()
}
