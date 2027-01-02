//! The offer has already been made when the driver stops at its first publication write.
use super::*;
use crate::store::{
    account_deletions::{MongoAccountDeletionStore, RECORDS},
    AuthEncryptionKey, MongoAuthStore,
};
use cma_auth::{
    AccessHandle, AuthStore, DurableSubjectTokens, SecretValue, SignInSubject, SubjectAuthState,
};
use layer2_core::{
    account_deletion::{
        AccountDeletion, AccountDeletionStore, ErasureStep, KeyReceipt, ResidueReport,
    },
    Authorization,
};
use std::time::{Duration, SystemTime};

async fn auth(db: &Database) -> MongoAuthStore {
    let key =
        AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    MongoAuthStore::open(db.client(), db.name(), "access", &key)
        .await
        .unwrap()
}

fn offer(owner: &SubjectId) -> SubjectAuthState {
    let mut row = SubjectAuthState::new(
        owner.clone(),
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: None,
            expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(300),
        }),
    );
    row.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("fixture-offer".into()),
        signing_key: SecretValue::new("fixture-proof".into()),
    });
    row
}

// Exercise the same catalog pass as erasure, then install the completed receipt fixture.
async fn complete(db: &Database, mut record: AccountDeletion) {
    let owner = record.subject.clone().unwrap();
    drain(db, owner.as_str(), &mut ErasureInventory::default()).await;
    assert_eq!(count(db, "sandbox_admissions").await, 0);
    let at = layer2_core::now_rfc3339();
    let fence = record
        .claim("worker", &at, Duration::from_secs(90))
        .unwrap();
    record.step = ErasureStep::VerifyNoResidue;
    record.residue = Some(ResidueReport {
        keys: KeyReceipt {
            remaining: 0,
            empty_at: Some(at.clone()),
        },
        ..Default::default()
    });
    record
        .complete(fence, &at, Duration::from_secs(30 * 86400))
        .unwrap();
    let mut fields = mongodb::bson::serialize_to_document(&record).unwrap();
    fields.remove("id");
    fields.remove("active_subject_hash");
    fields.remove("subject");
    fields.insert(
        "expire_at",
        mongodb::bson::DateTime::parse_rfc3339_str(record.expire_at.unwrap()).unwrap(),
    );
    let changed = db
        .collection::<Document>(RECORDS)
        .update_one(
            doc! {"_id": record.id.as_str()},
            doc! {
                "$set":fields, "$unset": {"active_subject_hash":1, "subject":1}
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_first_offer_cannot_outlive_reversed_or_expired_history_or_an_old_writer() {
    for (earlier, expire, legacy) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let (db, other, notice, release) = intercepted("update", "sandbox_admissions").await;
        let deletions = MongoAccountDeletionStore::open(&other).await.unwrap();
        let first = auth(&db).await;
        let second = auth(&other).await;
        let owner = SubjectId::new("owner");
        let a = if earlier {
            let a = deletions
                .request(&owner, "history", "2026-11-15T00:00:00Z")
                .await
                .unwrap();
            complete(&other, a.clone()).await;
            Some(a.id)
        } else {
            None
        };
        let mark = second.access_mark(&owner).await.unwrap().unwrap();
        let original = mark.clone();
        let delayed = offer(&owner);
        let task = tokio::spawn(async move {
            first
                .publish_fetched_access(&original, SignInSubject::Absent, delayed)
                .await
        });
        tokio::time::timeout(Duration::from_secs(15), notice.notified())
            .await
            .unwrap();
        let b = deletions.request(&owner, "erase", NOW).await.unwrap();
        let admissions = other.collection::<Document>("sandbox_admissions");
        let filter = doc! { "_id":owner.as_str() };
        assert!(!admissions
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
            .contains_key("access_mark"));
        if legacy {
            // State left by a release whose admission transaction only incremented the fence.
            admissions
                .update_one(filter, doc! { "$set":{ "access_mark":&mark } })
                .await
                .unwrap();
        }
        assert!(second.access_mark(&owner).await.unwrap().is_none());
        assert!(!second
            .publish_fetched_access(&mark, SignInSubject::Absent, offer(&owner))
            .await
            .unwrap());
        complete(&other, b.clone()).await;
        if let Some(a) = a {
            assert_eq!(deletions.latest(&owner).await.unwrap().unwrap().id, a);
        }
        if expire {
            other
                .collection::<Document>(RECORDS)
                .delete_one(doc! { "_id": b.id.as_str() })
                .await
                .unwrap();
            assert!(deletions.latest(&owner).await.unwrap().is_none());
        }
        assert!(!task.is_finished());
        release.send(()).unwrap();
        assert!(!task.await.unwrap().unwrap());
        assert!(second.subject(&owner).await.unwrap().is_none());
        assert_eq!(count(&other, "sandbox_admissions").await, 0);
        let fresh = second.access_mark(&owner).await.unwrap().unwrap();
        assert_ne!(mark, fresh);
        assert!(!second
            .publish_fetched_access(&mark, SignInSubject::Absent, offer(&owner))
            .await
            .unwrap());
        assert!(second
            .publish_fetched_access(&fresh, SignInSubject::Absent, offer(&owner))
            .await
            .unwrap());
        other.drop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_used_up_subject_cannot_gain_a_binding_after_erasure_selects_it() {
    let (db, other, notice, release) = intercepted("update", "sandbox_admissions").await;
    let deletions = MongoAccountDeletionStore::open(&other).await.unwrap();
    let first = auth(&db).await;
    let second = auth(&other).await;
    let owner = SubjectId::new("owner");
    let old = SubjectAuthState::new(
        owner.clone(),
        Authorization::none(),
        Default::default(),
        None,
    );
    assert!(second.insert_subject(old.clone()).await.unwrap());
    let mark = second.access_mark(&owner).await.unwrap().unwrap();
    let mut replacement = offer(&owner);
    replacement.revision += 1;
    replacement.token_generation += 1;
    let task = tokio::spawn(async move {
        let expected = SignInSubject::Current {
            incarnation: &old.incarnation,
            revision: old.revision,
        };
        first
            .publish_fetched_access(&mark, expected, replacement)
            .await
    });
    tokio::time::timeout(Duration::from_secs(15), notice.notified())
        .await
        .unwrap();
    deletions.request(&owner, "erase", NOW).await.unwrap();
    let selected = second.subject(&owner).await.unwrap().unwrap();
    assert!(selected.access_handle.is_none());
    release.send(()).unwrap();
    assert!(!task.await.unwrap().unwrap());
    let after = second.subject(&owner).await.unwrap().unwrap();
    assert_eq!(after.incarnation, selected.incarnation);
    assert!(after.access_handle.is_none());
    other.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn simultaneous_offers_share_a_mark_and_an_array_cannot_stand_in_for_it() {
    let db = database().await;
    let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
    let first = auth(&db).await;
    let second = auth(&db).await;
    let owner = SubjectId::new("owner");
    let (one, two) = tokio::join!(first.access_mark(&owner), second.access_mark(&owner));
    let mark = one.unwrap().unwrap();
    assert_eq!(two.unwrap().as_ref(), Some(&mark));
    let (left, right) = tokio::join!(
        first.publish_fetched_access(&mark, SignInSubject::Absent, offer(&owner)),
        second.publish_fetched_access(&mark, SignInSubject::Absent, offer(&owner)),
    );
    assert_ne!(left.unwrap(), right.unwrap());
    let other = SubjectId::new("other");
    assert!(!second
        .publish_fetched_access(&mark, SignInSubject::Absent, offer(&other))
        .await
        .unwrap());
    let other_mark = first.access_mark(&other).await.unwrap().unwrap();
    db.collection::<Document>("sandbox_admissions")
        .update_one(
            doc! { "_id":other.as_str() },
            doc! { "$set": { "access_mark":[&other_mark] } },
        )
        .await
        .unwrap();
    assert!(first.access_mark(&other).await.is_err());
    assert!(!first
        .publish_fetched_access(&other_mark, SignInSubject::Absent, offer(&other))
        .await
        .unwrap());
    assert!(second.subject(&other).await.unwrap().is_none());
    assert!(deletions.active(&other).await.unwrap().is_none());
    db.drop().await.unwrap();
}

// Keep only command names and transaction identity. The inserted document
// and the admission mark never enter the trace.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn marked_publication_checks_deletion_under_the_fence_before_writing() {
    use crate::store::auth::SUBJECTS;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let events = commands.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let cmd = &event.command;
        let operation = match event.command_name.as_str() {
            "update" if cmd.get_str("update").ok() == Some("sandbox_admissions") => "fence",
            "find" if cmd.get_str("find").ok() == Some("sandbox_admissions") => "mark",
            "find" if cmd.get_str("find").ok() == Some(RECORDS) => "standing",
            "insert" if cmd.get_str("insert").ok() == Some(SUBJECTS) => "insert",
            "update" if cmd.get_str("update").ok() == Some(SUBJECTS) => "replace",
            "commitTransaction" => "commit",
            "abortTransaction" => "abort",
            _ => return,
        };
        events.lock().unwrap().push((
            operation,
            cmd.get_document("lsid").ok().cloned(),
            cmd.get_i64("txnNumber").ok(),
            cmd.get_bool("startTransaction").unwrap_or(false),
            cmd.get_bool("autocommit").ok(),
        ));
    }));
    let name = format!("cma_publication_{}", uuid::Uuid::new_v4().simple());
    let db = Client::with_options(options).unwrap().database(&name);
    let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
    let store = auth(&db).await;
    let owner = SubjectId::new("owner");
    let check = |expected: &[&str], skip: usize| {
        let trace = std::mem::take(&mut *commands.lock().unwrap());
        assert_eq!(
            trace.iter().map(|entry| entry.0).collect::<Vec<_>>(),
            expected
        );
        for (index, entry) in trace.iter().enumerate().skip(skip) {
            assert!(entry.1.is_some() && entry.1 == trace[skip].1);
            assert!(entry.2.is_some() && entry.2 == trace[skip].2);
            assert_eq!(entry.3, index == skip);
            assert_eq!(entry.4, Some(false));
        }
    };
    commands.lock().unwrap().clear();
    let mark = store.access_mark(&owner).await.unwrap().unwrap();
    check(&["mark", "fence", "standing", "fence", "mark", "commit"], 1);
    assert_eq!(
        store.access_mark(&owner).await.unwrap().as_ref(),
        Some(&mark)
    );
    check(&["mark", "standing"], 2);
    let first = offer(&owner);
    let version = SignInSubject::Current {
        incarnation: &first.incarnation,
        revision: 1,
    };
    assert!(!store
        .publish_fetched_access("", SignInSubject::Absent, first.clone())
        .await
        .unwrap());
    assert!(!store
        .publish_fetched_access(&mark, SignInSubject::Unfenced, first.clone())
        .await
        .unwrap());
    let mut incomplete = first.clone();
    incomplete.access_handle = None;
    assert!(!store
        .publish_fetched_access(&mark, SignInSubject::Absent, incomplete)
        .await
        .unwrap());
    check(&[], 0);
    assert!(!store
        .publish_fetched_access("wrong", SignInSubject::Absent, first.clone())
        .await
        .unwrap());
    check(&["fence", "abort"], 0);
    assert!(store
        .publish_fetched_access(&mark, SignInSubject::Absent, first.clone())
        .await
        .unwrap());
    check(&["fence", "standing", "insert", "commit"], 0);
    let mut next = offer(&owner);
    next.revision = 2;
    next.token_generation = 2;
    assert!(store
        .publish_fetched_access(&mark, version, next.clone())
        .await
        .unwrap());
    check(&["fence", "standing", "replace", "commit"], 0);
    assert!(!store
        .publish_fetched_access(&mark, version, next)
        .await
        .unwrap());
    check(&["fence", "standing", "replace", "abort"], 0);
    deletions.request(&owner, "erase", NOW).await.unwrap();
    // A legacy admission can still match its mark while deletion is active.
    db.collection::<Document>("sandbox_admissions")
        .update_one(
            doc! { "_id":owner.as_str() },
            doc! { "$set":{ "access_mark":&mark } },
        )
        .await
        .unwrap();
    commands.lock().unwrap().clear();
    assert!(store.access_mark(&owner).await.unwrap().is_none());
    check(&["mark", "standing"], 2);
    assert!(!store
        .publish_fetched_access(&mark, SignInSubject::Absent, offer(&owner))
        .await
        .unwrap());
    check(&["fence", "standing", "abort"], 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn only_the_current_verification_lease_may_read_the_binding() {
    use layer2_core::StoreError;
    let db = database().await;
    let store = auth(&db).await;
    let owner = SubjectId::new("owner");
    let row = offer(&owner);
    let mark = store.access_mark(&owner).await.unwrap().unwrap();
    assert!(store
        .publish_fetched_access(&mark, SignInSubject::Absent, row.clone())
        .await
        .unwrap());
    let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let request = deletions.request(&owner, "erase", &at).await.unwrap();
    let records = db.collection::<Document>(RECORDS);
    let filter = doc! {"_id": request.id.as_str()};
    records
        .update_one(filter.clone(), doc! {"$set":{"step":"verify_no_residue"}})
        .await
        .unwrap();
    let receipt = deletions
        .claim_due("worker", &at, Duration::from_secs(90))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.erasure_binding(&receipt).await.unwrap(),
        row.access_handle
    );
    let mut wrong = receipt.clone();
    wrong.subject = Some(SubjectId::new("someone-else"));
    assert!(matches!(
        store.erasure_binding(&wrong).await,
        Err(StoreError::Unavailable(_))
    ));
    let mut missing = receipt.clone();
    missing.work.lease = None;
    assert!(matches!(
        store.erasure_binding(&missing).await,
        Err(StoreError::Unavailable(_))
    ));
    for (field, value) in [
        ("status", "pending"),
        ("step", "previous"),
        ("work.lease.token", "different"),
        ("work.lease.expires_at", "2000-01-01T00:00:00Z"),
    ] {
        let before = records.find_one(filter.clone()).await.unwrap().unwrap();
        let mut set = Document::new();
        set.insert(field, value);
        records
            .update_one(filter.clone(), doc! {"$set":set})
            .await
            .unwrap();
        assert!(
            matches!(
                store.erasure_binding(&receipt).await,
                Err(StoreError::Unavailable(_))
            ),
            "{field}"
        );
        records.replace_one(filter.clone(), before).await.unwrap();
        assert_eq!(
            store.erasure_binding(&receipt).await.unwrap(),
            row.access_handle
        );
    }
    db.drop().await.unwrap();
}
