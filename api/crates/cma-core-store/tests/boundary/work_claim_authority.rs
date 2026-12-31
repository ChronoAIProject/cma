use cma_core_store::work_claim_authority::{
    due_unleased, eligible,
    rules::{
        acquisition_deadline, held_expiry_plan, held_work_fence, server_time_test,
        AcquisitionDeadline, StoredTime,
    },
    without_ledger_maintenance,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, DateTime, Document};

#[test]
fn ordinary_claim_preserves_exact_bson_deadline_and_fence() {
    assert_eq!(held_work_fence("member", i64::MAX as u64), Some(i64::MAX));
    assert_eq!(held_work_fence("member", i64::MAX as u64 + 1), None);
    assert_eq!(held_work_fence("member", 0), None);
    assert_eq!(held_work_fence("", 1), None);
    assert_eq!(held_work_fence(" ", 1), Some(1));
    assert_eq!(acquisition_deadline(None), AcquisitionDeadline::Due);
    assert_eq!(
        acquisition_deadline(Some(20_000)),
        AcquisitionDeadline::Future(20_000)
    );

    let conditions = |filter: &Document| {
        filter
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap()
            .clone()
    };
    let date = |path: &str| doc! {"$convert":{"input":path,"to":"date","onError":Bson::Null,"onNull":Bson::Null}};
    let due =
        |path: &str| doc! {"$and":[{"$ne":[date(path),Bson::Null]},{"$lte":[date(path),"$$NOW"]}]};
    let canonical = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$";
    assert_eq!(
        due_unleased(),
        doc! {
            "work_pending":true,
            "work_ready_at":{"$regex":canonical},
            "$or":[
                {"work_lease_expires_at":Bson::Null},
                {"work_lease_expires_at":{"$regex":canonical}},
            ],
            "$expr":{"$and":[
                due("$work_ready_at"),
                {"$or":[
                    {"$in":[{"$type":"$work_lease_expires_at"},["missing","null"]]},
                    due("$work_lease_expires_at"),
                ]},
            ]},
        }
    );
    let (due, held) = (
        server_time_test(StoredTime::Due),
        server_time_test(StoredTime::Held),
    );
    assert_eq!((due.operator, due.refuse_unreadable), ("$lte", true));
    assert_eq!((held.operator, held.refuse_unreadable), ("$gt", true));
    let expiry = held_expiry_plan();
    assert_eq!(
        (expiry.read, expiry.copy, expiry.expiry),
        (
            "$work_lease_expires_at",
            "$record.work.lease.expires_at",
            StoredTime::Held
        )
    );
    let eligible_filter = eligible("1970-01-01T00:00:20Z").unwrap();
    let mut expected = conditions(&due_unleased());
    expected.push(Bson::Document(
        doc! {"$gt": [DateTime::from_millis(20_000), "$$NOW"]},
    ));
    assert_eq!(conditions(&eligible_filter), expected);
    assert_eq!(eligible("no date"), Err(SandboxStoreError::Conflict));
    assert_eq!(
        without_ledger_maintenance(doc! {"_id": "sbx_claim", "ledger_maintenance": Bson::Null}),
        doc! {"_id": "sbx_claim", "ledger_maintenance": {"$exists": false}}
    );
}
