use cma_core_store::work_schema::active_receiver_renewal::{
    live_receiver_filter, renewal_update,
    rules::{
        receiver_epoch, receiver_write, renew_readback_proves_applied, renewal_deadline,
        ReceiverEpoch, ReceiverRenewal, ReceiverWrite,
    },
};
use mongodb::bson::doc;

#[test]
fn receiver_filter_preserves_exact_epoch_and_revision_witness() {
    let filter = |epoch, delivery| {
        live_receiver_filter(
            Some((doc! {"_id":"sandbox"}, 5, 9)),
            "member",
            epoch,
            delivery,
        )
    };
    assert!(filter(0, true).unwrap().is_none());
    assert!(filter(i64::MAX as u64 + 1, true).is_err());
    assert_eq!(
        receiver_epoch(i64::MAX as u64),
        ReceiverEpoch::Stored(i64::MAX)
    );
    assert_eq!(receiver_epoch(0), ReceiverEpoch::Unowned);
    let expected = |revision| {
        doc! {
            "_id":"sandbox", "runtime_generation":5_i64, "owner_epoch":7_i64,
            "active_credential_receiver.epoch":7_i64, "active_credential_receiver.member":"member",
            "active_credential_receiver.write_fence":9_i64,
            "$and":[{"$expr":{"$and":[
                {"$eq":[{"$type":"$active_credential_receiver"},"object"]},
                {"$eq":[{"$type":"$active_credential_receiver.member"},"string"]},
                {"$in":[{"$type":"$owner_epoch"},["int","long"]]},
                {"$in":[{"$type":"$runtime_generation"},["int","long"]]},
                {"$in":[{"$type":"$active_credential_receiver.epoch"},["int","long"]]},
                {"$in":[{"$type":"$active_credential_receiver.write_fence"},["int","long"]]},
                {"$in":[{"$type":"$active_credential_receiver.expires_at_ms"},["int","long"]]},
                revision,
                {"$eq":["$active_credential_receiver.runtime","$record.runtime"]},
                {"$eq":["$active_credential_receiver.lease",{"$ifNull":["$op_lease",null]}]},
                {"$gt":["$active_credential_receiver.expires_at_ms",{"$toLong":"$$NOW"}]},
            ]}}],
        }
    };
    assert_eq!(
        filter(7, true).unwrap().unwrap(),
        expected(doc! {"$eq":["$active_credential_receiver.revision","$revision"]})
    );
    assert_eq!(
        filter(7, false).unwrap().unwrap(),
        expected(doc! {"$literal":true})
    );
    assert!(live_receiver_filter(None, "member", 7, true)
        .unwrap()
        .is_none());
}

#[test]
fn renewal_changes_only_after_the_original_write_or_readback() {
    assert_eq!(renewal_deadline(1_000), Some(4_000));
    assert_eq!(renewal_deadline(i64::MAX), None);
    assert_eq!(
        renewal_update(4_000),
        vec![
            doc! {"$set":{"active_credential_receiver.expires_at_ms": {"$max":["$active_credential_receiver.expires_at_ms",4_000_i64,{"$add":[{"$toLong":"$$NOW"},3_000_i64]}]}}}
        ]
    );
    for (write, expected) in [
        (ReceiverWrite::Matched(0), ReceiverRenewal::Lost),
        (ReceiverWrite::Matched(1), ReceiverRenewal::Applied),
        (ReceiverWrite::Matched(2), ReceiverRenewal::Lost),
        (ReceiverWrite::Refused, ReceiverRenewal::Lost),
        (ReceiverWrite::Uncertain, ReceiverRenewal::ReadBack),
    ] {
        assert_eq!(receiver_write(write), expected);
    }
    assert!(renew_readback_proves_applied(7, 9, 20, 30, 7, 9, 30));
    assert!(!renew_readback_proves_applied(7, 9, 30, 30, 7, 9, 30));
    assert!(!renew_readback_proves_applied(7, 9, 20, 30, 7, 10, 35));
    assert!(!renew_readback_proves_applied(7, 9, 20, 30, 8, 9, 35));
    assert!(!renew_readback_proves_applied(7, 9, 20, 30, 7, 9, 29));
}
