use super::*;
use crate::store::sandbox_usage_export::records::Stream;
use layer2_core::sandbox::{SandboxStatus, SandboxWorkState, SandboxWorkStep};

pub(in crate::store::sandbox_usage_export) const OWNERS: [&str; 5] = [
    "00000000-0000-4000-8000-000000000001", // funded
    "00000000-0000-4000-8000-000000000002", // no wallet
    "00000000-0000-4000-8000-000000000003", // zero balance
    "00000000-0000-4000-8000-000000000004", // predates capture
    "00000000-0000-4000-8000-000000000005", // retired
];

pub(in crate::store::sandbox_usage_export) fn capture_config() -> UsageCaptureConfig {
    let mut capture = config();
    capture.completeness_enabled = true;
    capture
}

pub(in crate::store::sandbox_usage_export) async fn seed(uri: &str) -> Database {
    let now = layer2_core::sandbox_usage::timestamp(&layer2_core::now_rfc3339()).unwrap();
    let start = (now / 60 - 10) * 60;
    let at = |seconds| {
        layer2_core::rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
    };
    let created_at = at(start);
    let minute = at(start + 60);
    let two_minutes = at(start + 120);
    let mut fixture = Fixture::with_uri(uri, false).await;
    let mut retained = fixture.parent_at(OWNERS[3], Some(1), &created_at).await;
    fixture
        .store
        .checkpoint_usage_one(retained.id.as_str(), &minute)
        .await
        .unwrap();
    fixture.prepare().await;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(capture_config()))
        .await
        .unwrap();
    let capture = fixture.capture();
    // Close the pre-capture interval first. A zero-duration observation at
    // enrollment records the current binding for the next complete minute.
    retained.revision += 1;
    retained.updated_at = minute.clone();
    fixture
        .store
        .save_sandbox(1, retained.clone())
        .await
        .unwrap();
    capture
        .baseline(&fixture.store, &two_minutes, 4)
        .await
        .unwrap();
    let stream = fixture
        .db
        .collection::<Document>(STREAMS)
        .find_one(doc! {"sandbox_id": retained.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stream.get_str("owner").unwrap(), OWNERS[3]);
    let stream = Stream::read(&stream).unwrap();
    assert_eq!(
        stream.capture_start,
        layer2_core::sandbox_usage::timestamp(&minute).unwrap()
    );
    assert_eq!(
        stream.last_ended_at,
        layer2_core::sandbox_usage::timestamp(&two_minutes).unwrap()
    );
    assert!(!stream.complete_lifecycle && stream.first_revision > 1);

    for owner in &OWNERS[..3] {
        let parent = fixture.parent_at(owner, Some(1), &created_at).await;
        fixture
            .store
            .checkpoint_usage_one(parent.id.as_str(), &minute)
            .await
            .unwrap();
        if [OWNERS[0], OWNERS[1]].contains(owner) {
            fixture
                .store
                .checkpoint_usage_one(parent.id.as_str(), &two_minutes)
                .await
                .unwrap();
        }
    }

    let mut retired = fixture.parent_at(OWNERS[4], Some(1), &created_at).await;
    retired.status = SandboxStatus::Retired;
    retired.revision += 1;
    retired.updated_at = minute.clone();
    retired.retired_at = Some(minute.clone());
    retired.purge_after = Some(two_minutes.clone());
    retired.runtime = None;
    retired.credential.delivered = false;
    retired.credential.current = None;
    retired.work = SandboxWorkState::new(SandboxWorkStep::Purge, two_minutes.clone());
    fixture
        .store
        .save_sandbox(1, retired.clone())
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(retired.id.as_str(), &two_minutes)
        .await
        .unwrap();
    let retired_usage = fixture.store.usage(&retired.id).await.unwrap().unwrap();
    assert!(!retired_usage.allocation.running);
    assert_eq!(retired_usage.allocation.cpu_millis, 0);
    assert_eq!(
        retired_usage.allocation.disk_gib, 0,
        "Retired requires released storage"
    );

    use futures_util::TryStreamExt;
    let rows: Vec<Document> = fixture
        .db
        .collection(CAPTURES)
        .find(doc! {})
        .sort(doc! {"stream_id": 1, "revision": 1})
        .limit(33)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!((1..=32).contains(&rows.len()));
    for row in rows {
        assert!(capture
            .project_one(row.get_str("_id").unwrap(), now)
            .await
            .unwrap());
    }
    let funded = fixture
        .db
        .collection::<Document>(STREAMS)
        .find_one(doc! {"owner": OWNERS[0]})
        .await
        .unwrap()
        .unwrap();
    let funded = Stream::read(&funded).unwrap();
    // A measured declaration inherits the already closed allocation timeline.
    for _ in 0..2 {
        assert!(capture.backfill_completeness(&funded.id).await.unwrap());
    }
    super::super::measured::mongo_tests::shadow_correction(capture, fixture.db.clone(), funded)
        .await;
    let observed: std::collections::BTreeSet<_> = fixture
        .wire_events()
        .await
        .iter()
        .map(|event| event["owner_ref"]["subject"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        observed,
        OWNERS.map(ToOwned::to_owned).into_iter().collect()
    );
    fixture.db
}
