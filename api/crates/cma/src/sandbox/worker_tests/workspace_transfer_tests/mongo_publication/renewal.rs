use super::*;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::Collection;
use tokio::task::JoinHandle;

#[derive(Default)]
pub(super) struct InitializationGate {
    received: Notify,
    release: Notify,
}

impl InitializationGate {
    pub(super) async fn hold_reply(&self) {
        self.received.notify_one();
        self.release.notified().await;
    }

    pub(super) async fn wait_for_renewal(
        &self,
        pending: &mut JoinHandle<Result<(), SandboxStoreError>>,
        rows: &Collection<Document>,
        admitted: &Workspace,
        requests: &Mutex<Vec<InitializeWorkspaceRequest>>,
    ) {
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::select! {
                () = self.received.notified() => {}
                result = &mut *pending => panic!("initializer finished before its reply was held: {result:?}"),
            }
        })
        .await
        .expect("initializer receives the first Workspace request");

        assert!(admitted.work.execution.is_none());
        let claim_revision = admitted.revision + 1;
        let policy_revision = i64::try_from(claim_revision + 1).unwrap();
        let read = || async {
            rows.find_one(doc! {"_id": admitted.id.as_str()})
                .await
                .unwrap()
                .unwrap()
        };
        let before = read().await;
        assert_eq!(before.get_i64("revision").unwrap(), policy_revision);
        assert_eq!(before.get_str("status").unwrap(), "preparing");
        let stored = workspace_record(&before);
        assert_eq!(stored.work.execution, Some(Default::default()));
        let lease = operation(&before);
        let ordinary = stored.work.lease.as_ref().unwrap();
        let binding = before.get_document("workspace_operation_claim").unwrap();
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].authority_fence, lease.op_fence);
            assert_eq!(
                requests[0].provenance.as_ref().unwrap().originating_fence,
                lease.originating_fence()
            );
        }

        let extended = tokio::time::timeout(Duration::from_secs(12), async {
            tokio::select! {
                row = async {
                    loop {
                        let current = read().await;
                        if operation(&current).lease_until_ms > lease.lease_until_ms {
                            break current;
                        }
                        tokio::time::sleep(Duration::from_millis(30)).await;
                    }
                } => row,
                result = &mut *pending => panic!("initializer ended before its periodic renewal: {result:?}"),
            }
        })
        .await
        .expect("numbered renewal extends the held initializer while the reply is pending");

        let mut renewed = operation(&extended);
        renewed.lease_until_ms = lease.lease_until_ms;
        assert_eq!(renewed, lease);
        assert_eq!(
            extended.get_document("workspace_operation_claim").unwrap(),
            binding
        );
        assert_eq!(extended.get_i64("revision").unwrap(), policy_revision);
        assert_eq!(extended.get_str("status").unwrap(), "preparing");
        let updated = workspace_record(&extended);
        let updated_ordinary = updated.work.lease.as_ref().unwrap();
        assert_eq!(
            (&updated_ordinary.holder, updated_ordinary.fence),
            (&ordinary.holder, ordinary.fence)
        );
        assert!(updated_ordinary.expires_at > ordinary.expires_at);
        assert_eq!(
            extended.get_str("work_lease_expires_at").unwrap(),
            updated_ordinary.expires_at
        );
        assert_eq!(updated.work.execution, stored.work.execution);
        self.release.notify_one();
    }
}

fn operation(row: &Document) -> ActiveOpLease {
    mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap()
}

fn workspace_record(row: &Document) -> Workspace {
    mongodb::bson::deserialize_from_document(row.get_document("record").unwrap().clone()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn first_workspace_initialization_renews_after_policy_publication() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    exercise_publication(&admin, &uri, false, PublicationRace::PeriodicRenewal).await;
}
