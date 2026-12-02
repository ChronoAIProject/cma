use super::*;
use crate::account_deletion::{AccountDeletionError, AccountStanding, OpeningAccountStanding};
use tokio::sync::Notify;

#[derive(Default)]
struct Standing {
    erasing: Mutex<Option<SubjectId>>,
    reads: Mutex<Vec<SubjectId>>,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.reads.lock().unwrap().push(subject.clone());
        Ok(self.erasing.lock().unwrap().as_ref() == Some(subject))
    }
}

#[tokio::test]
async fn sandbox_detail_refuses_erasure_acknowledged_during_hierarchy_read() {
    for (caller, erasing) in [
        ("owner", "owner"),
        ("recipient", "recipient"),
        ("recipient", "owner"),
    ] {
        let f = fixture().await;
        grant(&f, true).await;
        let standing = Arc::new(Standing::default());
        let account_standing: Arc<dyn AccountStanding> = standing.clone();
        let entered = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let reads = HierarchyReadService::new(Arc::new(BufferedStore {
            projected: false,
            inner: f.store.clone(),
            sandbox: None,
            dependency_failure: false,
            gate: Some((entered.clone(), resume.clone())),
        }))
        .with_resource_access(Arc::new(
            ResourceAccessService::new(f.store, f.authority)
                .with_account_standing(account_standing.clone()),
        ));
        let context = context(caller);
        let opening = OpeningAccountStanding::check(&account_standing, &context.caller.subject)
            .await
            .unwrap()
            .unwrap();
        let read = reads.sandbox_authorized_with_opening_standing(
            &context,
            Some("request-credential"),
            &f.parent.id,
            Some(&opening),
        );
        let erase = async {
            tokio::time::timeout(Duration::from_secs(2), entered.notified())
                .await
                .expect("opening authorization must reach the hierarchy read");
            if caller == erasing && caller == "owner" {
                assert_eq!(*standing.reads.lock().unwrap(), [SubjectId::new(caller)]);
            }
            *standing.erasing.lock().unwrap() = Some(SubjectId::new(erasing));
            resume.notify_one();
        };
        let (result, ()) = tokio::join!(read, erase);
        assert!(matches!(
            result,
            Err(HierarchyReadError::Access(
                ResourceAccessError::AccountDeletionInProgress
            ))
        ));
        if caller == "owner" {
            assert_eq!(
                *standing.reads.lock().unwrap(),
                [SubjectId::new(caller), SubjectId::new(caller)]
            );
        }
    }
}
