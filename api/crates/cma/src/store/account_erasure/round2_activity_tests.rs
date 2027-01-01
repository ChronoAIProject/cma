//! Operator activity keeps its audit identity while explicit subject details are erased.
use super::{tests::*, *};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityStore, ActivityTarget, DetailKey,
};
use mongodb::bson::{doc, Document};

fn activity(actor: &str, target: &str, subject: &str) -> ActivityRecord {
    let mut record = ActivityRecord::new(ActivityAction::Delete, ActivityOutcome::Succeeded)
        .by(SubjectId::new(actor))
        .on(ActivityTarget::Resource(target.into()));
    record.at = NOW.into();
    record.detail.record(DetailKey::Subject, subject);
    record
        .detail
        .record(DetailKey::CorrelationId, "operator-audit");
    record.detail.record(DetailKey::Status, "completed");
    record
}

async fn append(db: &Database, record: &ActivityRecord) -> Document {
    let store = crate::store::activity::open(
        db.client(),
        db.name(),
        std::time::Duration::from_secs(86400),
    )
    .await
    .unwrap();
    store.append(record).await.unwrap();
    row(db, &record.id.0).await
}

async fn row(db: &Database, id: &str) -> Document {
    db.collection::<Document>("activity")
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn personal_actor_audit_is_deleted_and_cannot_claim_its_target() {
    let db = database().await;
    let original = activity("a", "sandbox:removed-sandbox", "a");
    append(&db, &original).await;
    let mut inventory = ErasureInventory::default();
    drain(&db, "a", &mut inventory).await;
    assert_eq!(count(&db, "activity").await, 0);
    assert!(inventory.sandboxes.is_empty());
    db.drop().await.unwrap();
}

/// The runs one catalog pass for subject `a` takes when `foreign` rows of
/// another owner sort before the one row naming `a`, and the rows left after it.
async fn runs_past(foreign: usize) -> (usize, u64) {
    let db = database().await;
    let theirs = append(&db, &activity("survivor", "sandbox:theirs", "survivor")).await;
    if foreign > 0 {
        let rows = (0..foreign).map(|n| {
            let mut row = theirs.clone();
            row.insert("_id", format!("aaa-{n:05}"));
            row
        });
        let activity = db.collection::<Document>("activity");
        activity.insert_many(rows).await.unwrap();
    }
    let mut named = ActivityRecord::new(ActivityAction::Delete, ActivityOutcome::Succeeded)
        .by(SubjectId::new("operator"))
        .on(ActivityTarget::Subject(SubjectId::new("a")));
    named.at = NOW.into();
    append(&db, &named).await;

    let (subject, mut inventory) = (SubjectId::new("a"), ErasureInventory::default());
    let (mut cursor, mut erased, mut runs) = (Cursor::default(), 0, 0);
    loop {
        runs += 1;
        assert!(runs <= 200, "the catalog pass did not finish");
        let batch = erase_records_for_test(
            &db,
            &[Target {
                subject: &subject,
                inventory: &inventory,
            }],
            &mut cursor,
            NOW,
            TransactionDrainQualification::fixture(),
        )
        .await
        .unwrap();
        acknowledge_test_batch(&mut inventory, &batch, "a");
        erased += batch.deleted.get("activity").copied().unwrap_or(0);
        if !batch.has_more {
            break;
        }
    }
    let left = count(&db, "activity").await;
    db.drop().await.unwrap();
    assert_eq!(erased, 1, "the row naming the subject is erased");
    (runs, left)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn pages_of_another_owners_activity_do_not_each_cost_a_run() {
    let (baseline, _) = runs_past(0).await;
    // Five full pages of another owner's rows precede the row to erase.
    let (runs, left) = runs_past(5 * 500 + 100).await;
    assert_eq!(left, 2_601, "another owner's activity must survive");
    assert_eq!(
        runs, baseline,
        "a page that erases nothing must not cost a run"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_run_stores_its_cursor_after_its_budget_of_untouched_pages() {
    let (baseline, _) = runs_past(0).await;
    // Sixty-four full pages are exactly the budget: the same run erases.
    let (runs, left) = runs_past(64 * 500).await;
    assert_eq!(left, 32_001, "another owner's activity must survive");
    assert_eq!(runs, baseline, "the budget is sixty-four untouched pages");
    // Sixty-five full pages: one more than a single run reads past.
    let (runs, left) = runs_past(65 * 500).await;
    assert_eq!(left, 32_501, "another owner's activity must survive");
    assert_eq!(
        runs,
        baseline + 1,
        "the cursor is stored once the run's budget of untouched pages is spent"
    );
}

#[test]
fn malformed_or_template_target_never_establishes_sandbox_identity() {
    for target in [
        "sandbox:",
        "sandbox::events",
        "sandbox:{id}",
        "sandbox:id:unexpected",
        "sandbox:id:events:events",
        "sandbox: id",
        "sandbox:id/child",
        "sandbox:沙箱",
        "/v1/sandboxes/{id}/runtime-update",
    ] {
        let row = doc! {"record":{"target":{"kind":"resource","id":target}}};
        assert_eq!(
            super::identity_activity::sandbox_target(&row),
            None,
            "{target}"
        );
    }
    for target in ["sandbox:concrete-A_9", "sandbox:concrete-A_9:events"] {
        let row = doc! {"record":{"target":{"kind":"resource","id":target}}};
        assert_eq!(
            super::identity_activity::sandbox_target(&row),
            Some("concrete-A_9")
        );
    }
    let wrong_kind = doc! {"record":{"target":{"kind":"subject","id":"sandbox:concrete-A_9"}}};
    assert_eq!(super::identity_activity::sandbox_target(&wrong_kind), None);
}
