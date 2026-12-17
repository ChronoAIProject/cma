use super::*;
use crate::turns::routed::{
    delivery_tests::accepted,
    projection_store_tests::delta,
    test_support::{supported, Setup},
};
use serde_json::json;

async fn snapshot(setup: &Setup) -> (Box<Lease>, ReplayProjection) {
    let mut lease = accepted(setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let mut projection = ReplayProjection::new("resp_1".into());
    projection
        .project(&delta(0, "small snapshot"), &body, false, "failed")
        .unwrap();
    setup
        .journal()
        .save_projection(&mut lease, &projection)
        .await
        .unwrap();
    (lease, projection)
}

#[tokio::test]
async fn small_snapshots_are_self_contained_and_survive_restart_with_exact_bytes() {
    let setup = Setup::new(supported()).await;
    let before = setup.server.memory.rows.lock().unwrap().len();
    let (mut lease, projection) = snapshot(&setup).await;
    let reference = lease.state.projection.as_ref().unwrap();
    assert!(reference.versions.is_empty());
    let encoded = STANDARD.decode(reference.inline.as_ref().unwrap()).unwrap();
    assert_eq!(encoded, bytes(&projection).unwrap());
    assert_eq!(encoded.len(), reference.len);
    assert_eq!(hash(&encoded), reference.hash);
    assert!(encoded.len() <= INLINE_BYTES);
    // Claim, immutable body chunks and reply binding are the only new records;
    // publishing the small snapshot adds no projection child records.
    {
        let rows = setup.server.memory.rows.lock().unwrap();
        assert!(rows.len() > before);
        for (id, row) in rows.iter() {
            let opened = cmaeg_core::seal::open_interaction(
                &crate::ingress::routing_plan::fixture::keys(),
                id,
                &row.blob,
            )
            .unwrap();
            let value: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
            assert_ne!(value["kind"], KIND);
        }
    }
    setup.journal().release(&mut lease).await.unwrap();
    let resumed = accepted(&setup).await;
    let restored = setup
        .journal()
        .load_projection(&resumed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bytes(&restored).unwrap(), encoded);
}

#[tokio::test]
async fn malformed_inline_representation_hash_length_and_dual_authority_are_rejected() {
    for mutation in 0..7 {
        let setup = Setup::new(supported()).await;
        let (mut lease, _) = snapshot(&setup).await;
        setup.journal().release(&mut lease).await.unwrap();
        setup.server.change(&setup.target().id, |state| {
            let reference = &mut state["projection"];
            match mutation {
                0 => reference["inline"] = "invalid base64!".into(),
                1 => reference["hash"] = "0".repeat(64).into(),
                2 => reference["len"] = (reference["len"].as_u64().unwrap() + 1).into(),
                3 => reference["versions"] = json!([1]),
                4 => reference["slot"] = 2.into(),
                5 => reference["len"] = (INLINE_BYTES + 1).into(),
                6 => reference
                    .as_object_mut()
                    .unwrap()
                    .remove("inline")
                    .map(|_| ())
                    .unwrap(),
                _ => unreachable!(),
            }
        });
        let resumed = accepted(&setup).await;
        assert!(matches!(
            setup.journal().load_projection(&resumed).await,
            Err(ExecutionError::Corrupt)
        ));
    }
}

#[tokio::test]
async fn large_snapshots_keep_the_legacy_chunk_representation_readable() {
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let mut projection = ReplayProjection::new("resp_1".into());
    projection
        .project(&delta(0, &"large".repeat(1000)), &body, false, "failed")
        .unwrap();
    setup
        .journal()
        .save_projection(&mut lease, &projection)
        .await
        .unwrap();
    let reference = lease.state.projection.as_ref().unwrap();
    assert!(reference.inline.is_none());
    assert!(!reference.versions.is_empty());
    assert!(serde_json::to_value(reference)
        .unwrap()
        .get("inline")
        .is_none());
    setup.journal().release(&mut lease).await.unwrap();
    let resumed = accepted(&setup).await;
    let restored = setup
        .journal()
        .load_projection(&resumed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bytes(&restored).unwrap(), bytes(&projection).unwrap());
}
