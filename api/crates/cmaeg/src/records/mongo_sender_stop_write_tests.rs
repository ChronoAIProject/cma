use super::*;
use cma_resource_execution_protocol::{
    sender::SenderStopReceiptV1, Digest, Generation, OpaqueId, ProtocolError,
};
use cmaeg_core::seal::MasterKeyRing;
use serde_json::json;

pub(super) async fn exercise_writes(a: &SenderStopRecords, b: &SenderStopRecords) {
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
    let stop = SenderStopWrite::Receipt(&receipt);
    let barrier = SenderStopWrite::Barrier {
        sequence: receipt.barrier_sequence,
        effects: &receipt.effects,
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
    let wrong = SenderStopWrite::Barrier {
        sequence: receipt.barrier_sequence.successor().unwrap(),
        effects: &receipt.effects,
    };
    let (first, second) = tokio::join!(
        a.write(&keys, &admitted, barrier),
        b.write(&keys, &admitted, wrong),
    );
    let (winner, loser) = if first.is_ok() {
        (barrier, second)
    } else {
        (wrong, first)
    };
    assert_eq!(loser, Err(SenderStopWriteError::Conflict));
    let mut mismatched = receipt.clone();
    mismatched.barrier_sequence = Generation::new(8).unwrap();
    assert!(matches!(
        a.write(&keys, &admitted, SenderStopWrite::Receipt(&mismatched))
            .await,
        Err(SenderStopWriteError::Invalid(
            ProtocolError::EvidenceMismatch
        ))
    ));
    let mut confirmed = receipt.clone();
    if let SenderStopWrite::Barrier { sequence, .. } = winner {
        confirmed.barrier_sequence = sequence;
    }
    let stop = SenderStopWrite::Receipt(&confirmed);
    let (left, right) = tokio::try_join!(
        a.write(&keys, &admitted, stop),
        b.write(&keys, &admitted, stop),
    )
    .unwrap();
    assert_eq!(left, right);
    assert_eq!(left.receipt(), Some(&confirmed));
    assert_eq!(
        b.recover(&keys, &admitted, SenderStopWrite::Request)
            .await
            .unwrap()
            .receipt(),
        Some(&confirmed)
    );
    assert_eq!(
        b.recover(&keys, &admitted, stop)
            .await
            .unwrap()
            .receipt()
            .unwrap()
            .effects
            .unresolved_count,
        1
    );
    assert_eq!(
        a.recover(&keys, &admitted, SenderStopWrite::Receipt(&mismatched))
            .await,
        Err(SenderStopWriteError::Conflict)
    );
    assert_eq!(
        b.recover(&other_keys(), &admitted, stop).await,
        Err(SenderStopWriteError::PendingEvidence)
    );
    let raw = b
        .load(request.original_key().unwrap().as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.stage, SenderStopStage::ReceiptRecorded);
    assert_eq!(raw.revision, 3);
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
    let keys = crate::ingress::routing_plan::fixture::keys();
    let admin = db.client().database("admin");
    for (command, intent, revision) in [
        ("insert", SenderStopWrite::Request, 1),
        (
            "update",
            SenderStopWrite::Barrier {
                sequence: receipt.barrier_sequence,
                effects: &receipt.effects,
            },
            2,
        ),
        ("update", SenderStopWrite::Receipt(&receipt), 3),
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
            b.recover(&keys, &admitted, intent).await.unwrap(),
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
