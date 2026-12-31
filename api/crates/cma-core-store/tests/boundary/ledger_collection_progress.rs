use super::{agent_log_legacy_proof::UnansweredStore, legacy_receipts::sandbox};
use cma_core_store::{
    agent_log_segments::log_store::SegmentLogStore,
    ledger_collection_progress::{
        progress, progress_start, read, retain, retention_required, rules::*, stored_marker,
        update, LedgerParents, MARKER,
    },
};
use layer2_core::{
    sandbox::{
        store::{
            ledger_collection::{LedgerCollectorMutation, LedgerCollectorProgressV1},
            SandboxStoreError,
        },
        Sandbox, SandboxHome,
    },
    SandboxId,
};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest};
use mongodb::{
    bson::{self, doc, Bson, Document},
    Collection,
};

/// Rows that only carry the Sandbox record. A row without one is corrupt.
struct Rows;
impl LedgerParents for Rows {
    fn sandboxes(&self) -> &Collection<Document> {
        unreachable!("no test here reads the database")
    }
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        let record = document.get("record").cloned().unwrap_or(Bson::Null);
        bson::deserialize_from_bson(record)
            .map_err(|_| SandboxStoreError::Corrupt("undecodable Sandbox".into()))
    }
    fn query(filter: Document) -> Document {
        filter
    }
    fn without_claim(filter: Document) -> Document {
        filter
    }
}

fn first() -> LedgerCollectorProgressV1 {
    LedgerCollectorProgressV1::new("a".repeat(64), 1, 7, "b".repeat(64), 10, 20).unwrap()
}

fn marked(progress: &LedgerCollectorProgressV1) -> Document {
    doc! { MARKER: bson::serialize_to_bson(progress).unwrap() }
}

#[test]
fn a_parent_is_held_by_its_marker_or_home() {
    let row = |released: Option<bool>| {
        let mut parent = sandbox("sbx_ledger");
        parent.lifecycle.home = released.map(|released| {
            Box::new(SandboxHome {
                request: HomeVolumeRequest {
                    volume_id: "home-a".into(),
                    sandbox_id: "sbx_ledger".into(),
                    policy: HomeVolumePolicy {
                        mode: HomeVolumeMode::LegacySnapshot,
                        storage_class: "storage-a".into(),
                        capacity_gib: 16,
                        template_name: String::new(),
                        template_generation: String::new(),
                    },
                    scope: None,
                },
                receipt: None,
                released,
                native_pool: None,
            })
        });
        doc! { "record": bson::serialize_to_bson(&parent).unwrap() }
    };
    assert!(!retention_required::<Rows>(&row(None)).unwrap());
    assert!(!retention_required::<Rows>(&row(Some(true))).unwrap());
    assert!(retention_required::<Rows>(&row(Some(false))).unwrap());
    // A marker of any type holds the parent, also one that cannot be decoded.
    for (kind, value) in super::bson_values::every_value() {
        assert!(
            retention_required::<Rows>(&doc! { MARKER: value }).unwrap(),
            "{kind}"
        );
    }
    assert!(matches!(
        retention_required::<Rows>(&doc! {}),
        Err(SandboxStoreError::Corrupt(text)) if text == "undecodable Sandbox"
    ));
}

#[test]
fn a_stored_marker_is_absent_malformed_or_decoded() {
    let progress = first();
    assert_eq!(stored_marker(&doc! {}), StoredMarker::Absent);
    assert_eq!(
        stored_marker(&marked(&progress)),
        StoredMarker::Decoded(progress.clone())
    );
    for (kind, value) in super::bson_values::every_value() {
        let stored = stored_marker(&doc! { MARKER: value });
        assert_eq!(stored, StoredMarker::Malformed, "{kind}");
    }
    assert_eq!(read(&doc! {}).unwrap(), None);
    assert_eq!(read(&marked(&progress)).unwrap(), Some(progress));
}

#[test]
fn a_marker_refusal_keeps_its_words() {
    let refusal = |document: Document| match read(&document) {
        Err(SandboxStoreError::Corrupt(text)) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refusal(doc! { MARKER: Bson::Null }),
        "ledger collection progress is malformed"
    );
    let mut invalid = first();
    invalid.revision = 0;
    assert_eq!(
        refusal(marked(&invalid)),
        "ledger collection progress is invalid"
    );
}

#[test]
fn a_hold_starts_with_a_first_progress() {
    let progress = first();
    assert!(starts_collection(&progress_start(&progress)));
    let claimed = progress
        .apply(LedgerCollectorMutation::Claim {
            holder_sha256: "c".repeat(64),
            now: 20,
            expires_at: 30,
        })
        .unwrap();
    assert!(!starts_collection(&progress_start(&claimed)));
    let start = progress_start(&progress);
    for changed in [
        ProgressStart {
            valid: false,
            ..start
        },
        ProgressStart {
            revision: 2,
            ..start
        },
        ProgressStart { fence: 2, ..start },
        ProgressStart { sweep: 2, ..start },
        ProgressStart {
            pending: true,
            ..start
        },
        ProgressStart {
            page: true,
            ..start
        },
        ProgressStart {
            cursor: true,
            ..start
        },
        ProgressStart {
            acknowledged: true,
            ..start
        },
        ProgressStart {
            complete: true,
            ..start
        },
    ] {
        assert!(!starts_collection(&changed), "{changed:?}");
    }
    // Every later field is seen in the projection.
    let mut later = progress.clone();
    later.cursor = Some("page".into());
    later.last_ack_sha256 = Some("d".repeat(64));
    later.complete = true;
    later.sweep = 3;
    let seen = progress_start(&later);
    assert!(seen.cursor && seen.acknowledged && seen.complete && seen.sweep == 3);
    assert!(!seen.page && !seen.pending);

    let same = <LedgerCollectorProgressV1 as PartialEq>::eq;
    assert_eq!(hold_step(None, &progress, same), HoldStep::Write);
    assert_eq!(hold_step(Some(&progress), &progress, same), HoldStep::Kept);
    assert_eq!(
        hold_step(Some(&claimed), &progress, same),
        HoldStep::Conflict
    );
    assert!(progress_changes(&claimed, &progress, same));
    assert!(!progress_changes(&progress, &progress, same));
}

/// Parents of a database that never answers.
struct Unread(UnansweredStore);

impl LedgerParents for Unread {
    fn sandboxes(&self) -> &Collection<Document> {
        self.0.agents()
    }
    fn read_sandbox(_: &Document) -> Result<Sandbox, SandboxStoreError> {
        unreachable!("no parent arrives")
    }
    fn query(filter: Document) -> Document {
        filter
    }
    fn without_claim(filter: Document) -> Document {
        filter
    }
}

#[tokio::test]
async fn an_unread_parent_is_never_held_or_changed() {
    let parents = Unread(UnansweredStore::new(true).await);
    let id = SandboxId("sbx_ledger".into());
    let unavailable = |error| matches!(error, SandboxStoreError::Unavailable(_));
    assert!(unavailable(progress(&parents, &id).await.unwrap_err()));
    let claim = || LedgerCollectorMutation::Claim {
        holder_sha256: "c".repeat(64),
        now: 20,
        expires_at: 30,
    };
    let last = i64::MAX as u64;
    for revision in [7, last] {
        let held = retain(&parents, &id, revision, first()).await;
        assert!(unavailable(held.unwrap_err()));
        let changed = update(&parents, &id, revision, 1, claim()).await;
        assert!(unavailable(changed.unwrap_err()));
    }
    // A revision that no row can store is refused before the first read.
    let refused = |error: SandboxStoreError, name: &str| match error {
        SandboxStoreError::Corrupt(text) => assert!(text.contains(name), "{text}"),
        other => panic!("{other:?}"),
    };
    let held = retain(&parents, &id, last + 1, first()).await;
    refused(held.unwrap_err(), "collector parent revision");
    let changed = update(&parents, &id, last + 1, 1, claim()).await;
    refused(changed.unwrap_err(), "collector parent revision");
    let changed = update(&parents, &id, 7, last + 1, claim()).await;
    refused(changed.unwrap_err(), "collector revision");
}
