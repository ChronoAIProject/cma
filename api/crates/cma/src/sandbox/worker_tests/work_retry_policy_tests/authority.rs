use crate::sandbox::worker::fenced_timeout::{Confirmed, TimeoutPersistence};
use crate::sandbox::worker_tests::harness::fenced_mongo::Fixture;
use mongodb::bson::{doc, Bson};

pub(super) async fn assert_retry_requires_exact_authority(fixture: &Fixture, ready_at_ms: i64) {
    let ctx = &fixture.ctx;
    let phases = fixture.store.sandbox_phases("reviving");
    let id = doc! { "_id": ctx.resource_id() };
    let original = fixture.rows.find_one(id.clone()).await.unwrap().unwrap();
    let lease = original.get_document("op_lease").unwrap();
    let authority = [
        ("op_lease.op_id", lease["op_id"].clone()),
        ("op_lease.op_kind", lease["op_kind"].clone()),
        ("op_lease.phase", lease["phase"].clone()),
        ("op_lease.owner_member", lease["owner_member"].clone()),
        ("op_lease.deadline_at_ms", lease["deadline_at_ms"].clone()),
        ("owner_epoch", original["owner_epoch"].clone()),
        ("runtime_generation", original["runtime_generation"].clone()),
        ("op_attempt", original["op_attempt"].clone()),
        (
            "op_quiescence_target",
            original["op_quiescence_target"].clone(),
        ),
    ];
    for (field, valid) in authority {
        fixture
            .rows
            .update_one(
                id.clone(),
                doc! { "$set": { field: Bson::Array(vec![valid]) } },
            )
            .await
            .unwrap();
        let before = fixture.rows.find_one(id.clone()).await.unwrap();
        assert_eq!(
            phases.schedule_retry(ctx, ready_at_ms).await.unwrap(),
            Confirmed::Superseded,
            "{field}"
        );
        assert_eq!(
            fixture.rows.find_one(id.clone()).await.unwrap(),
            before,
            "{field}"
        );
        fixture
            .rows
            .replace_one(id.clone(), original.clone())
            .await
            .unwrap();
    }

    // Old rows can omit the zero attempt or store it as BSON null.
    for mutation in [
        doc! { "$unset": { "op_attempt": "" } },
        doc! { "$set": { "op_attempt": Bson::Null } },
    ] {
        fixture.rows.update_one(id.clone(), mutation).await.unwrap();
        assert_eq!(
            phases.schedule_retry(ctx, ready_at_ms).await.unwrap(),
            Confirmed::Applied(())
        );
        fixture
            .rows
            .replace_one(id.clone(), original.clone())
            .await
            .unwrap();
    }
}
