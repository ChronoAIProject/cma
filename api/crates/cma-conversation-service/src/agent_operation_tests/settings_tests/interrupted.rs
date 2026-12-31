use super::*;
use std::time::Duration;
use tokio::sync::mpsc;

struct Registry {
    initial: AgentRuntimeInputSender,
    writer: AgentRuntimeInputSender,
    reconnects: mpsc::UnboundedSender<AgentRuntimeInputSender>,
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for Registry {
    async fn resolve_for_settings(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: full_capabilities(),
            input: self.initial.clone(),
        })
    }

    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: full_capabilities(),
            input: self.writer.clone(),
        })
    }

    async fn reconnect_settings_writer(
        &self,
        _: &AgentRuntimeTarget,
        input: &AgentRuntimeInputSender,
    ) -> Result<(), AgentRuntimeError> {
        self.reconnects.send(input.clone()).unwrap();
        Ok(())
    }

    async fn fence(&self, _: &layer2_core::AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn cancelled_after_commit_before_receipt_recovers_the_admitted_update() {
    exercise_interruption(true).await;
}

#[tokio::test(start_paused = true)]
async fn ambiguous_dispatch_recovers_the_actual_writer_after_a_replacement() {
    exercise_interruption(false).await;
}

#[tokio::test(start_paused = true)]
async fn refused_settings_admission_keeps_the_connection() {
    let store = Arc::new(RejectingConversationStore::default());
    let ready = test_agent(AgentStatus::Ready, None);
    seed_active_parent(&store.inner).await;
    store.create_agent(ready.clone()).await.unwrap();
    store.reject_commits.store(true, Ordering::SeqCst);
    let (writer, writes) = recording_sender(Ok(()));
    let (reconnects, mut retired) = mpsc::unbounded_channel();
    let registry = Arc::new(Registry {
        initial: writer.clone(),
        writer,
        reconnects,
    });
    let service = AgentOperationService::new(store.clone(), registry);
    assert!(matches!(
        service
            .update_settings(&owner(), &ready.id, desired())
            .await,
        Err(AgentOperationError::Unavailable(_))
    ));
    assert_eq!(store.get_agent(&ready.id).await.unwrap().unwrap(), ready);
    assert!(writes.lock().unwrap().is_empty());
    assert!(tokio::time::timeout(Duration::from_secs(1), retired.recv())
        .await
        .is_err());
}

async fn exercise_interruption(hold: bool) {
    let store = Arc::new(RejectingConversationStore {
        hold_commit_reply: hold.then(Default::default),
        ..Default::default()
    });
    let ready = test_agent(AgentStatus::Ready, None);
    seed_active_parent(&store.inner).await;
    store.create_agent(ready.clone()).await.unwrap();
    let (initial, unused) = recording_sender(Ok(()));
    let (writer, writes) = recording_sender(Err(layer3_adapter::AdapterError::Unavailable(
        "receipt lost".into(),
    )));
    let (reconnects, mut retired) = mpsc::unbounded_channel();
    let registry = Arc::new(Registry {
        initial,
        writer,
        reconnects,
    });
    let service = AgentOperationService::new(store.clone(), registry.clone());
    let id = ready.id.clone();
    let request =
        tokio::spawn(async move { service.update_settings(&owner(), &id, desired()).await });
    let expected = if let Some(entered) = &store.hold_commit_reply {
        entered.notified().await;
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        &registry.initial
    } else {
        assert!(matches!(
            request.await.unwrap(),
            Err(AgentOperationError::DeliveryAmbiguous { .. })
        ));
        &registry.writer
    };
    assert!(unused.lock().unwrap().is_empty());
    assert_eq!(writes.lock().unwrap().len(), usize::from(!hold));
    assert!(store
        .get_agent(&ready.id)
        .await
        .unwrap()
        .unwrap()
        .settings_pending());
    let retired_writer = tokio::time::timeout(Duration::from_secs(1), retired.recv())
        .await
        .expect("an admitted settings update was stranded")
        .unwrap();
    assert!(retired_writer.same_channel(expected));
    assert!(retired.try_recv().is_err());
}
