use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, OnceLock,
};

use cma_access::{
    account_standing::{AccountDeletionError, AccountStanding, OpeningAccountStanding},
    deferred_standing::{
        peek_deferred_opening_standing, require_deferred_opening_standing,
        scope_deferred_opening_standing, DeferredStandingRefusal,
    },
};
use cma_types::SubjectId;

struct Standing {
    calls: AtomicUsize,
    erasing: Result<bool, AccountDeletionError>,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.erasing.clone()
    }
}

#[tokio::test]
async fn opening_reuses_only_the_same_source_and_subject() {
    let backing = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let source: Arc<dyn AccountStanding> = backing.clone();
    let other: Arc<dyn AccountStanding> = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let amy = SubjectId::new("amy");
    let ben = SubjectId::new("ben");
    let opening = OpeningAccountStanding::check(&source, &amy)
        .await
        .unwrap()
        .unwrap();
    assert!(opening.covers(&source.clone(), &amy));
    assert!(!opening.covers(&source, &ben));
    assert!(!opening.covers(&other, &amy));
    assert_eq!(backing.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn deferred_scope_preserves_denial_order_and_does_not_publish_it() {
    for (erasing, expected) in [
        (Ok(true), Err(DeferredStandingRefusal::Erasing)),
        (
            Err(AccountDeletionError::Conflict),
            Err(DeferredStandingRefusal::Unavailable),
        ),
        (Ok(false), Ok(())),
    ] {
        let backing = Arc::new(Standing {
            calls: AtomicUsize::new(0),
            erasing: erasing.clone(),
        });
        let source: Arc<dyn AccountStanding> = backing.clone();
        let subject = SubjectId::new("amy");
        let published = Arc::new(OnceLock::new());
        let (answer, standing) = scope_deferred_opening_standing(
            source.clone(),
            subject.clone(),
            published.clone(),
            None,
            async {
                assert_eq!(
                    require_deferred_opening_standing(&SubjectId::new("ben")).await,
                    Ok(())
                );
                assert_eq!(backing.calls.load(Ordering::SeqCst), 0);
                let peek = peek_deferred_opening_standing(&source, &subject).unwrap();
                assert_eq!(peek.await, expected);
                assert_eq!(require_deferred_opening_standing(&subject).await, expected);
                assert_eq!(require_deferred_opening_standing(&subject).await, Ok(()));
                17
            },
        )
        .await;
        assert_eq!(answer, 17);
        assert_eq!(backing.calls.load(Ordering::SeqCst), 1);
        match erasing {
            Ok(false) => {
                assert!(standing.unwrap().unwrap().covers(&source, &subject));
                assert!(published.get().unwrap().covers(&source, &subject));
            }
            Ok(true) => {
                assert!(matches!(standing, Ok(None)));
                assert!(published.get().is_none());
            }
            Err(error) => {
                assert!(matches!(standing, Err(actual) if actual == error));
                assert!(published.get().is_none());
            }
        }
    }
}
