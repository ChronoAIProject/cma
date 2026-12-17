use super::*;

impl RestartedSession {
    pub(in super::super) fn start_replay(
        &mut self,
        channel: &ConversationChannel,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> bool {
        if !std::mem::take(&mut self.replay_history) {
            return false;
        }
        let conversation = channel.conversation_id.clone().unwrap();
        // Return the channel so its recorder can commit and acknowledge the replay.
        self.replay = Some(tokio::spawn(async move {
            replay_retained_history(&conversation, &updates).await
        }));
        true
    }
}

impl RuntimeBoundary {
    pub(in super::super) async fn wait_for_restart_replay(&self) {
        let replay = {
            let mut restarts = self.restarted_sessions.lock().unwrap();
            let [restart] = restarts.as_mut_slice() else {
                panic!("expected exactly one typed Restart acknowledgement");
            };
            restart
                .replay
                .take()
                .expect("Restart opened a replay stream")
        };
        replay.await.unwrap().unwrap();
    }
}

async fn replay_retained_history(
    conversation: &str,
    updates: &mpsc::Sender<ConversationUpdate>,
) -> layer3_adapter::Result<()> {
    use layer3_adapter::{
        RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate, SessionUpdate,
    };
    let (ack, mut acknowledged) = mpsc::channel(1);
    let chunk = || layer3_adapter::ContentChunk::new(ContentBlock::from("prior turn"));
    // Match the real ACP bridge: initialize and load replies have receipts
    // but no effect, and historical assistant output has no prompt authority.
    let effects = [
        None,
        Some(ConversationUpdate::Said(SessionUpdate::UserMessageChunk(
            chunk(),
        ))),
        Some(
            ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(chunk()))
                .without_prompt_evidence(),
        ),
        None,
    ];
    let stream_id = uuid::Uuid::new_v4().to_string();
    for (index, effect) in effects.into_iter().enumerate() {
        let source = RuntimeOutputSource {
            stream_id: stream_id.clone(),
            cursor: index as u64 + 1,
            native_conversation_id: conversation.into(),
            payload_sha256: format!("{index:064x}"),
        };
        updates
            .send(ConversationUpdate::RuntimeOutput {
                receipt: RuntimeOutputReceipt::new(source.clone(), ack.clone()),
                update: effect.map(|update| RuntimeOutputUpdate::new(update, true)),
            })
            .await
            .map_err(|_| AdapterError::Unavailable("restart output receiver closed".into()))?;
        let receipt = tokio::time::timeout(Duration::from_secs(3), acknowledged.recv())
            .await
            .map_err(|_| {
                AdapterError::Unavailable("restart output acknowledgment timed out".into())
            })?;
        assert_eq!(receipt, Some(source));
    }
    Ok(())
}
