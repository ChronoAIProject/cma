use cma_usage::report_retirement::{
    report_retirement_fenced, report_sweep_batch, report_sweep_order, retirement_fence,
    retirement_write, sweep_succeeded, ChildFamily,
};
use mongodb::bson::{doc, Bson};

#[test]
fn retirement_keeps_exact_parent_and_delete_receipt() {
    let ordinary = doc! {"_id":"report","state":"running","generation":4_i64};
    let expected = doc! {
        "_id":"report","state":"running","reserved":true,"generation":4_i64,
        "kind":{"$exists":false},"projection_generation":{"$exists":false},
    };
    assert_eq!(retirement_fence(&ordinary).unwrap(), expected);
    let mut wrong_type = ordinary.clone();
    wrong_type.insert("generation", 4_i32);
    assert!(retirement_fence(&wrong_type).is_err());

    let retained = doc! {
        "_id":"report","state":"view_ready","generation":5_i64,
        "kind":"retained_view_v1","projection_generation":Bson::Null,
    };
    let (filter, update) = retirement_write(&retained).unwrap();
    let clock = doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1_000_i64]}};
    assert_eq!(
        filter,
        doc! {
            "_id":"report","state":"view_ready","reserved":true,"generation":5_i64,
            "kind":"retained_view_v1","projection_generation":Bson::Null,
            "$expr":{"$or":[
                {"$lte":["$logical_expires_at",&clock]},
                {"$and":[{"$eq":["$kind","retained_view_v1"]},
                    {"$lte":[{"$ifNull":["$retire_after",9_223_372_036_854_775_807_i64]},clock]}]},
            ]},
        }
    );
    assert_eq!(
        update,
        vec![doc! {"$set":{
            "state":"view_retired","expires_at":Bson::Null,"cleanup_at":"$$NOW",
        }}]
    );
    assert_eq!(
        retirement_write(&ordinary).unwrap().1,
        vec![doc! {"$set":{
            "state":"retired","expires_at":Bson::Null,"cleanup_at":"$$NOW",
        }}]
    );

    use ChildFamily::{Charts, Contributors, Derived, Rows};
    assert_eq!(
        report_sweep_order(false),
        [Some(Rows), Some(Charts), None, None]
    );
    assert_eq!(
        report_sweep_order(true),
        [Some(Rows), Some(Charts), Some(Derived), Some(Contributors)]
    );
    let partial = report_sweep_batch(65, 64);
    assert_eq!(
        (partial.count, partial.remaining, partial.exhausted),
        (64, 0, false)
    );
    let exact = report_sweep_batch(64, 64);
    assert_eq!(
        (exact.count, exact.remaining, exact.exhausted),
        (64, 0, true)
    );
    let empty = report_sweep_batch(0, 0);
    assert_eq!(
        (empty.count, empty.remaining, empty.exhausted),
        (0, 0, true)
    );

    assert!(sweep_succeeded(
        &doc! {"n":64_i32,"writeErrors":Vec::<Bson>::new()},
        64
    ));
    assert!(sweep_succeeded(&doc! {"n":64_i64}, 64));
    assert!(!sweep_succeeded(&doc! {"n":63_i64}, 64));
    assert!(!sweep_succeeded(
        &doc! {"n":64_i64,"writeErrors":[{"code":8}]},
        64
    ));
    assert!(!sweep_succeeded(
        &doc! {"n":64_i64,"writeConcernError":Bson::Null},
        64
    ));
    assert!(report_retirement_fenced(1));
    assert!(!report_retirement_fenced(0));
    assert!(!report_retirement_fenced(2));
    use cma_usage::{report_cleanup_deadline, report_sweep_limit};
    assert_eq!(report_sweep_limit(64), 65);
    assert_eq!(report_sweep_limit(0), 1);
    assert_eq!(report_cleanup_deadline(10), Some(70));
    assert_eq!(report_cleanup_deadline(u64::MAX - 60), Some(u64::MAX));
    assert_eq!(report_cleanup_deadline(u64::MAX - 59), None);
}
