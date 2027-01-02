use super::*;
use crate::SignInSubject;
use layer2_core::Authorization;

#[tokio::test]
async fn the_owner_mark_stays_locked_through_insert_and_replace() {
    let store = MemoryAuthStore::default();
    let owner = SubjectId::new("owner");
    let mark = store.access_mark(&owner).await.unwrap().unwrap();
    assert!(!mark.is_empty());
    assert_eq!(
        store.access_mark(&owner).await.unwrap().as_ref(),
        Some(&mark)
    );
    let mut next = SubjectAuthState::new(
        owner.clone(),
        Authorization::none(),
        Default::default(),
        None,
    );
    let first = next.incarnation.clone();
    for expected in [
        SignInSubject::Absent,
        SignInSubject::Current {
            incarnation: &first,
            revision: 1,
        },
    ] {
        for (given, previous) in [
            ("foreign", expected),
            (mark.as_str(), SignInSubject::Unfenced),
        ] {
            assert!(!store
                .publish_fetched_access(given, previous, next.clone())
                .await
                .unwrap());
        }
        // A single poll must reach the blocked row write with the mark held.
        // Releasing it even one await early would let removal race that write.
        let rows = store.subjects.lock().await;
        let mut writing = store.publish_fetched_access(&mark, expected, next.clone());
        assert!(futures_util::poll!(&mut writing).is_pending());
        assert!(store.marks.try_lock().is_err());
        drop(rows);
        assert!(writing.await.unwrap());
        assert!(store.marks.try_lock().is_ok());
        assert_eq!(
            store.subject(&owner).await.unwrap().unwrap().revision,
            next.revision
        );
        next.revision += 1;
    }
    let wrong = SignInSubject::Current {
        incarnation: "different",
        revision: 2,
    };
    assert!(!store
        .publish_fetched_access(&mark, wrong, next)
        .await
        .unwrap());
    assert_eq!(store.subject(&owner).await.unwrap().unwrap().revision, 2);
    store.remove_subject(&owner).await;
    assert_ne!(store.access_mark(&owner).await.unwrap(), Some(mark));
}

#[tokio::test]
async fn admission_checks_availability_then_reads_the_mark_under_lock() {
    let store = MemoryAuthStore::default();
    let owner = SubjectId::new("owner");
    let mut marks = store.marks.lock().await;
    store.set_unavailable(true);
    let mut denied = store.access_mark(&owner);
    assert!(matches!(
        futures_util::poll!(&mut denied),
        std::task::Poll::Ready(Err(StoreError::Unavailable(_)))
    ));
    assert!(marks.is_empty());
    store.set_unavailable(false);
    let mut read = store.access_mark(&owner);
    assert!(futures_util::poll!(&mut read).is_pending());
    marks.insert(owner.clone(), "winner".to_owned());
    drop(marks);
    assert_eq!(read.await.unwrap().as_deref(), Some("winner"));
    store.set_unavailable(true);
    assert!(store.access_mark(&owner).await.is_err());
    assert_eq!(store.marks.lock().await[&owner], "winner");
}
