use cma_usage::allocated_projection_rules::{
    projection_next_cursor, projection_page, projection_row,
};

#[test]
fn allocated_projection_keeps_the_page_and_cursor_contract() {
    let page = projection_page("capture-A");
    assert_eq!(
        (page.after, page.complete, page.limit),
        ("capture-A", false, 32)
    );
    let failed = projection_row("capture-B", &Err::<bool, _>("unavailable"));
    assert_eq!((failed.after, failed.held), ("capture-B", true));
    let already_done = projection_row("capture-C", &Ok::<_, ()>(false));
    assert_eq!(
        (already_done.after, already_done.held),
        ("capture-C", false)
    );
    assert_eq!(
        projection_next_cursor(Err::<String, _>("unavailable")),
        None
    );
    assert_eq!(projection_next_cursor(Ok::<_, ()>("")), Some(""));
    assert_eq!(
        projection_next_cursor(Ok::<_, ()>("capture-D")),
        Some("capture-D")
    );
}

#[cfg(feature = "reporting")]
mod retained {
    use cma_usage::allocated_projection::{run_allocated_projection, AllocatedProjectionSource};
    use mongodb::{
        bson::{doc, Document},
        Client, Collection,
    };
    use std::time::Duration;
    use tokio::{
        sync::{mpsc, watch},
        time::timeout,
    };
    use uuid::Uuid;

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        Baseline(usize),
        Project(String),
    }

    struct Source {
        captures: Collection<Document>,
        calls: mpsc::UnboundedSender<Call>,
    }

    #[async_trait::async_trait]
    impl AllocatedProjectionSource for Source {
        type Error = ();

        fn captures(&self) -> Collection<Document> {
            self.captures.clone()
        }

        async fn baseline(&self, _at: &str, limit: usize) -> Result<(), Self::Error> {
            self.calls.send(Call::Baseline(limit)).unwrap();
            Err(())
        }

        async fn project(&self, capture: &str, _now: u64) -> Result<bool, Self::Error> {
            self.calls.send(Call::Project(capture.into())).unwrap();
            if capture == "a-held" {
                Err(())
            } else {
                Ok(false)
            }
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn allocated_projection_continues_after_baseline_and_row_failures() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("MongoDB test fixture");
        let client = Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!("projection_fixture_{}", Uuid::new_v4().simple()));
        let captures = database.collection::<Document>("captures");
        captures
            .insert_many([
                doc! {"_id": "c-pending", "complete": false},
                doc! {"_id": "b-complete", "complete": true},
                doc! {"_id": "a-held", "complete": false},
            ])
            .await
            .unwrap();
        let (send, mut calls) = mpsc::unbounded_channel();
        let (stop, receiver) = watch::channel(false);
        let mut worker = tokio::spawn(run_allocated_projection(
            Source {
                captures,
                calls: send,
            },
            receiver,
        ));
        let actual = timeout(Duration::from_secs(10), async {
            [calls.recv().await, calls.recv().await, calls.recv().await]
        })
        .await;
        let stopped = stop.send(true);
        let joined = timeout(Duration::from_secs(10), &mut worker).await;
        if joined.is_err() {
            worker.abort();
            let _ = worker.await;
        }
        database.drop().await.unwrap();
        stopped.unwrap();
        joined.unwrap().unwrap();
        assert_eq!(
            actual.unwrap(),
            [
                Some(Call::Baseline(32)),
                Some(Call::Project("a-held".into())),
                Some(Call::Project("c-pending".into())),
            ]
        );
    }
}
