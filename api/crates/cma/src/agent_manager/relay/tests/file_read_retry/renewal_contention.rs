use super::*;
use mongodb::bson::{doc, Document};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn public_file_read_recovers_a_conflicting_renewal_only_for_the_same_live_owner() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let runtime = Runtime::start().await;
    for drain in [false, true] {
        let steady = Steady::bind(&uri, &runtime, false).await;
        let authority = steady.authority().await;
        let db = &steady.db;
        let members = db.collection::<Document>("cma_agent_manager_members");
        let mut writer = db.client().start_session().await.unwrap();
        writer.start_transaction().await.unwrap();
        let change = if drain {
            doc! {"$set": {"draining": true}}
        } else {
            doc! {"$inc": {"effect_revision": 1_i64}}
        };
        assert_eq!(
            members
                .update_one(doc! {"_id":"steady-owner","draining":false}, change)
                .session(&mut writer)
                .await
                .unwrap()
                .modified_count,
            1
        );
        let before = dispatches(&runtime);
        let release = async {
            tokio::time::timeout(Duration::from_secs(2), async {
                while runtime.counts.challenge.load(SeqCst) == before.0 {
                    runtime.counts.entered.notified().await;
                }
            })
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(2350)).await;
            writer.commit_transaction().await.unwrap();
        };
        let (reply, ()) = tokio::join!(steady.read(Method::GET, "content"), release);
        if drain {
            assert_eq!(
                (reply.0, reply.1.as_str()),
                (503, "agent_owner_unavailable")
            );
            assert_eq!(since(&runtime, before), (1, 0, 0));
        } else {
            assert_eq!(reply.0, 200, "{reply:?}");
            assert_eq!(since(&runtime, before), (2, 2, 1));
            steady.verify_owner(&authority).await;
        }
        steady.close().await;
    }
}
