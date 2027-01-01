use super::*;
use layer2_core::sandbox::store::SandboxMutationGuard;
use layer2_core::sandbox::{AgentUpdateOutcome, SandboxStatus};
use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[path = "reopen_contention_tests.rs"]
mod contention;

struct Recorder {
    entered: Notify,
    release: Notify,
    committed: Mutex<Vec<u64>>,
    refusal: Option<AgentConversationError>,
}

#[async_trait::async_trait]
impl AgentUpdateRecorder for Recorder {
    async fn record_update(
        &self,
        _: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        _: &ConversationUpdate,
        _: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        panic!("startup must use lifecycle-fenced recording")
    }
    async fn record_reopen_update(
        &self,
        _: &AgentId,
        _: &AgentReopenGuard,
        _: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        _: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        self.entered.notify_one();
        self.release.notified().await;
        if let Some(refusal) = &self.refusal {
            return Err(refusal.clone());
        }
        let Some(receipt) = update.delivery_receipt() else {
            panic!("receipt required")
        };
        self.committed.lock().unwrap().push(receipt.source.cursor);
        Ok(AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        })
    }
}

fn guard() -> AgentReopenGuard {
    AgentReopenGuard {
        owner_restart: None,
        sandbox: SandboxMutationGuard {
            sandbox_id: layer2_core::SandboxId("sbx_reopen".into()),
            owner: layer2_core::SubjectId::new("owner"),
            expected_revision: 1,
            status: SandboxStatus::Reviving,
            op_lease: layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
                None,
                "reopen-fixture".into(),
                layer2_core::sandbox::lifecycle::MajorOpKind::ReviveSandbox,
                "fixture-worker".into(),
                1,
            ),
            runtime: None,
            background_checkpoint: None,
            checkpoint_epoch_high_water: 0,
        },
        agent_fence: 2,
        native_conversation_id: "original".into(),
        runtime_generation: 5,
    }
}

fn output(ack: mpsc::Sender<RuntimeOutputSource>) -> ConversationUpdate {
    ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                cursor: 1,
                native_conversation_id: "original".into(),
                payload_sha256: "a".repeat(64),
            },
            ack,
        ),
        update: None,
    }
}

#[tokio::test]
async fn reopen_ack_follows_commit_even_when_handshake_then_fails() {
    let recorder = Arc::new(Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: None,
    });
    let (send, mut receiver) = mpsc::channel(1);
    let (ack, mut acknowledged) = mpsc::channel(1);
    send.send(output(ack)).await.unwrap();
    let (fail, failed) = tokio::sync::oneshot::channel();
    let task_recorder = recorder.clone();
    let task = tokio::spawn(async move {
        drain(
            async {
                failed.await.unwrap();
                Err::<(), _>(AdapterError::Unavailable("load failed after replay".into()))
            },
            &mut receiver,
            task_recorder.as_ref(),
            &AgentId("agt_reopen".into()),
            &guard(),
            false,
        )
        .await
    });
    recorder.entered.notified().await;
    assert!(
        acknowledged.try_recv().is_err(),
        "parsing must not release retained output"
    );
    assert!(recorder.committed.lock().unwrap().is_empty());
    recorder.release.notify_one();
    let ack = tokio::time::timeout(Duration::from_secs(2), acknowledged.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ack.cursor, 1);
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);
    fail.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);
}

#[tokio::test]
async fn rejected_startup_commit_never_acknowledges_and_disconnect_ends_drain() {
    let recorder = Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: Some(AgentConversationError::StaleGeneration),
    };
    recorder.release.notify_one();
    let (send, mut receiver) = mpsc::channel(1);
    let (ack, mut acknowledged) = mpsc::channel(1);
    send.send(output(ack)).await.unwrap();
    assert!(drain(
        std::future::pending::<layer3_adapter::Result<()>>(),
        &mut receiver,
        &recorder,
        &AgentId("agt_reopen".into()),
        &guard(),
        false,
    )
    .await
    .is_err());
    assert!(acknowledged.try_recv().is_err());
    assert!(recorder.committed.lock().unwrap().is_empty());
    drop(send);
    assert!(tokio::time::timeout(
        Duration::from_secs(1),
        drain(
            std::future::pending::<layer3_adapter::Result<()>>(),
            &mut receiver,
            &recorder,
            &AgentId("agt_reopen".into()),
            &guard(),
            false,
        )
    )
    .await
    .unwrap()
    .is_err());
}

#[tokio::test]
async fn reopen_discontinuity_takes_precedence_over_a_completed_open_failure() {
    let recorder = Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: Some(AgentConversationError::ReopenOutputDiscontinuity),
    };
    let (send, mut receiver) = mpsc::channel(1);
    let (ack, mut acknowledged) = mpsc::channel(1);
    send.send(output(ack)).await.unwrap();
    let (fail, failed) = tokio::sync::oneshot::channel();
    let agent = AgentId("agt_reopen".into());
    let guard = guard();
    let drain = drain(
        async {
            failed.await.unwrap();
            Err::<(), _>(AdapterError::Unsupported("original open refusal".into()))
        },
        &mut receiver,
        &recorder,
        &agent,
        &guard,
        true,
    );
    tokio::pin!(drain);
    assert!(futures_util::poll!(&mut drain).is_pending());
    recorder.entered.notified().await;
    fail.send(()).unwrap();
    assert!(futures_util::poll!(&mut drain).is_pending());
    recorder.release.notify_one();
    assert_eq!(
        drain.await,
        Err(AdapterError::Rejected(OUTPUT_REFUSED.into()))
    );
    assert!(acknowledged.recv().await.is_none());
    assert!(recorder.committed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failed_ack_preserves_available_open_failure_after_the_commit_finishes() {
    for outcome in [
        Err(AdapterError::Unsupported(
            "original tool receipt refusal".into(),
        )),
        Err(AdapterError::Rejected("original initialize refusal".into())),
        Ok(()),
    ] {
        let expected = outcome.clone().err().unwrap_or_else(|| {
            AdapterError::Unavailable("runtime acknowledgement link ended".into())
        });
        let recorder = Arc::new(Recorder {
            entered: Notify::new(),
            release: Notify::new(),
            committed: Mutex::new(Vec::new()),
            refusal: None,
        });
        let (send, mut receiver) = mpsc::channel(1);
        let (ack, acknowledged) = mpsc::channel(1);
        send.send(output(ack)).await.unwrap();
        let (complete, completed) = tokio::sync::oneshot::channel();
        let task_recorder = recorder.clone();
        let task = tokio::spawn(async move {
            drain(
                async { completed.await.unwrap() },
                &mut receiver,
                task_recorder.as_ref(),
                &AgentId("agt_reopen".into()),
                &guard(),
                false,
            )
            .await
        });
        recorder.entered.notified().await;
        drop(acknowledged);
        complete.send(outcome).unwrap();
        tokio::task::yield_now().await;
        assert!(!task.is_finished(), "an admitted durable write must finish");
        assert!(recorder.committed.lock().unwrap().is_empty());
        recorder.release.notify_one();
        assert_eq!(task.await.unwrap(), Err(expected));
        assert_eq!(*recorder.committed.lock().unwrap(), [1]);
    }
}

#[tokio::test]
async fn failed_ack_does_not_wait_for_an_unresolved_open_or_publish_success() {
    let recorder = Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: None,
    };
    recorder.release.notify_one();
    let (send, mut receiver) = mpsc::channel(1);
    let (ack, acknowledged) = mpsc::channel(1);
    send.send(output(ack)).await.unwrap();
    drop(acknowledged);
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        drain(
            std::future::pending::<layer3_adapter::Result<()>>(),
            &mut receiver,
            &recorder,
            &AgentId("agt_reopen".into()),
            &guard(),
            false,
        ),
    )
    .await
    .expect("custody failure cannot wait on an unresolved open");
    assert_eq!(
        result,
        Err(AdapterError::Unavailable(
            "runtime acknowledgement link ended".into()
        ))
    );
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);
}

#[tokio::test]
async fn closed_update_receiver_preserves_an_open_failure_finishing_cleanup() {
    let recorder = Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: None,
    };
    let (send, mut receiver) = mpsc::channel(1);
    drop(send);
    let error = AdapterError::Unsupported("original open refusal".into());
    let result = drain(
        async {
            tokio::task::yield_now().await;
            Err::<(), _>(error.clone())
        },
        &mut receiver,
        &recorder,
        &AgentId("agt_reopen".into()),
        &guard(),
        false,
    )
    .await;
    assert_eq!(result, Err(error));
    assert!(recorder.committed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn admitted_retained_effect_commits_and_acks_and_retained_lost_fails() {
    use layer3_adapter::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };
    use layer3_adapter::RuntimeOutputUpdate;

    let root = IngressBudget::new(64 * 1024);
    let plan = |n| AllocationPlan::new("reopen output admitted", &[n]).unwrap();
    let policy = IngressOwnershipPolicy::new(
        root,
        ClassBounds::new(64 * 1024, plan(8192), plan(8192)).unwrap(),
    )
    .unwrap();
    let wrap = |inner| {
        ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::from_admitted(
            policy
                .reserve(IngressClass::Data, plan(4096))
                .unwrap()
                .initialize(|| inner),
        ))
    };

    let recorder = Recorder {
        entered: Notify::new(),
        release: Notify::new(),
        committed: Mutex::new(Vec::new()),
        refusal: None,
    };
    recorder.release.notify_one();
    let (send, mut receiver) = mpsc::channel(2);
    let (ack, mut acknowledged) = mpsc::channel(2);
    let (finish, finished) = tokio::sync::oneshot::channel();
    send.send(wrap(output(ack))).await.unwrap();
    let waiter = tokio::spawn(async move {
        let receipt = acknowledged.recv().await.expect("admitted receipt ACKed");
        assert_eq!(receipt.cursor, 1);
        finish.send(()).unwrap();
    });
    drain(
        async {
            finished.await.unwrap();
            Ok(())
        },
        &mut receiver,
        &recorder,
        &AgentId("agt_reopen".into()),
        &guard(),
        false,
    )
    .await
    .unwrap();
    waiter.await.unwrap();
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);

    // RetainedEffect(Lost) is rejected as a reopen output gap.
    let (tx, mut rx) = mpsc::channel(1);
    tx.send(wrap(ConversationUpdate::Lost { frames: 3 }))
        .await
        .unwrap();
    let err = drain(
        std::future::pending::<layer3_adapter::Result<()>>(),
        &mut rx,
        &recorder,
        &AgentId("agt_reopen".into()),
        &guard(),
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AdapterError::Unavailable(detail) if detail.contains("gap")));
}

#[test]
fn recorder_failure_bridge_preserves_all_original_variants() {
    use AgentConversationError as Error;
    use ReopenRecordingFailure as Failure;
    for (actual, expected) in [
        (Error::NotFound, Failure::NotFound),
        (Error::StaleGeneration, Failure::StaleGeneration),
        (Error::InvalidState("state"), Failure::InvalidState),
        (Error::Corrupt("corrupt".into()), Failure::Corrupt),
        (
            Error::ReopenOutputDiscontinuity,
            Failure::ReopenOutputDiscontinuity,
        ),
        (Error::CapacityExceeded, Failure::CapacityExceeded),
        (Error::Unavailable("retry".into()), Failure::Unavailable),
    ] {
        assert_eq!(recording_failure(&actual), expected);
    }
}
