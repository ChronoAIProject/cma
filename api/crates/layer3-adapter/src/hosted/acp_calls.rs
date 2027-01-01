//! RPC response deadlines advance only when startup output is durably acknowledged.
use std::time::{Duration, Instant};

use super::{Bridge, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE, SIGN_IN_DEADLINE};
use crate::hosted::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::make;
use crate::AdapterError;

struct RetainedLoad<'a>(&'a super::progress::ProgressSender<Option<tokio::time::Instant>>);

impl Drop for RetainedLoad<'_> {
    fn drop(&mut self) {
        self.0.send_replace(None);
    }
}

impl Bridge {
    pub(in crate::hosted) async fn call_prepared(
        &self,
        method: &str,
        params: &(impl serde::Serialize + Sync),
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let frame = self.call_prepared_frame(method, params, deadline).await?;
        rpc_result(method, frame)
    }

    // formal: blocked — Preserve the structured reply to distinguish refusal from a lost RPC. | Serde JSON and Tokio ACP transport | Allocate request storage, serialize the borrowed parameters and await the original structured frame. | hosted::acp::tests::settings_tests::rejected_model_has_no_configuration_effect_and_keeps_writer_usable
    pub(in crate::hosted) async fn call_prepared_frame(
        &self,
        method: &str,
        params: &(impl serde::Serialize + Sync),
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let _storage = super::ingress::identity::json_storage(self.ingress.as_ref(), params)?;
        let params = serde_json::to_value(params).map_err(|_| {
            make(
                AdapterError::Rejected,
                format_args!("runtime request could not be prepared"),
            )
        })?;
        self.call_frame_within(method, params, deadline).await
    }

    pub(in crate::hosted) async fn load_retained_session(
        &self,
        params: serde_json::Value,
    ) -> crate::Result<JsonFrame> {
        self.retained_history_deadline
            .send_replace(Some(tokio::time::Instant::now() + SIGN_IN_DEADLINE));
        let _loading = RetainedLoad(&self.retained_history_deadline);
        self.call_within("session/load", params, RETAINED_HISTORY_IDLE_DEADLINE)
            .await
    }

    pub(in crate::hosted) async fn load_retained_prepared(
        &self,
        params: &(impl serde::Serialize + Sync),
    ) -> crate::Result<JsonFrame> {
        self.retained_history_deadline
            .send_replace(Some(tokio::time::Instant::now() + SIGN_IN_DEADLINE));
        let _loading = RetainedLoad(&self.retained_history_deadline);
        self.call_prepared("session/load", params, RETAINED_HISTORY_IDLE_DEADLINE)
            .await
    }

    pub(in crate::hosted) async fn call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> crate::Result<JsonFrame> {
        self.call_within(method, params, CALL_DEADLINE).await
    }

    pub(in crate::hosted) async fn call_within(
        &self,
        method: &str,
        params: serde_json::Value,
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let frame = self.call_frame_within(method, params, deadline).await?;
        rpc_result(method, frame)
    }

    /// Keep structured errors available for provider-proved handshake outcomes.
    pub(in crate::hosted) async fn call_frame_within(
        &self,
        method: &str,
        params: serde_json::Value,
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let progress = if matches!(method, "initialize" | "session/load" | "session/resume") {
            self.output_observation().await
        } else {
            None
        };
        let mut waiting = self.begin(method, params).await?;
        let initialize = (method == "initialize").then(|| {
            let attempt_id = super::super::startup_timing::initialize_id(&self.request_namespace);
            let sent_at = Instant::now();
            tracing::info!(
                parent: None,
                event = "acp_startup",
                phase = "initialize_request_sent",
                agent_sha256 = %self.agent_correlation_digest,
                %attempt_id,
                "ACP initialize request sent"
            );
            (attempt_id, sent_at)
        });
        let waiting = async {
            let lost = |_| {
                make(
                    AdapterError::Unavailable,
                    format_args!("{method} lost its answer"),
                )
            };
            let Some(mut progress) = progress else {
                return tokio::time::timeout(deadline, waiting)
                    .await
                    .map_err(|_| {
                        make(
                            AdapterError::Unavailable,
                            format_args!("{method} was never answered"),
                        )
                    })?
                    .map_err(lost);
            };
            let idle = tokio::time::sleep(deadline);
            tokio::pin!(idle);
            loop {
                tokio::select! {
                    result = &mut waiting => return result.map_err(lost),
                    _ = &mut idle => return Err(make(AdapterError::Unavailable, format_args!("{method} made no durable output progress"))),
                    result = progress.changed() => {
                        if result.is_err() { return waiting.await.map_err(lost); }
                        idle.as_mut().reset(tokio::time::Instant::now() + deadline);
                    }
                }
            }
        };
        // Progress is durable ACK progress, never merely producer activity. An
        // absolute bound still limits a peer that keeps emitting output forever.
        let frame = tokio::time::timeout(SIGN_IN_DEADLINE, waiting)
            .await
            .map_err(|_| {
                make(
                    AdapterError::Unavailable,
                    format_args!("{method} exceeded its recovery deadline"),
                )
            })??;
        if let Some((attempt_id, sent_at)) = initialize {
            tracing::info!(
                parent: None,
                event = "acp_startup",
                phase = "initialize_reply_received",
                agent_sha256 = %self.agent_correlation_digest,
                %attempt_id,
                elapsed_ms = sent_at.elapsed().as_millis(),
                outcome = if frame.get("error").is_some() { "error" } else { "ok" },
                "ACP initialize reply received"
            );
        }
        Ok(frame)
    }
}

pub(in crate::hosted) fn rpc_result(method: &str, frame: JsonFrame) -> crate::Result<JsonFrame> {
    if let Some(error) = frame.get("error") {
        return Err(make(
            AdapterError::Rejected,
            format_args!("{method}: {error}"),
        ));
    }
    Ok(frame.into_result())
}

#[cfg(test)]
#[path = "acp_error_tests.rs"]
mod error_tests;

#[cfg(test)]
#[tokio::test]
async fn first_retained_output_must_match_ready() {
    use super::{ingress::fixture::fixture, output::HEADER_BYTES};
    use crate::hosted::update_relay::UpdateRelay;

    let fixture = fixture();
    fixture.activate().await;
    fixture
        .bridge
        .output
        .as_ref()
        .unwrap()
        .lock()
        .await
        .set_acknowledged_prefix(Some(2));
    assert_eq!(
        fixture.bridge.output_observation().await.unwrap().latest(),
        2
    );
    let (relay, capture) = UpdateRelay::capture_admitted(&fixture.policy).unwrap();
    let payload = serde_json::json!({
        "method": "session/update",
        "params": {
            "sessionId": "conversation",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "retained"}
            }
        }
    });
    let exact = fixture.retained(&payload, 3);
    let gap = fixture.retained(&payload, 4);
    for invalid in [gap.as_slice(), &exact[..HEADER_BYTES - 1]] {
        assert!(matches!(
            fixture.bridge.receive_output(invalid, &relay).await,
            Err(AdapterError::Rejected(_))
        ));
        assert!(capture.take().unwrap().is_none());
    }
    fixture.bridge.receive_output(&exact, &relay).await.unwrap();
    let delivery = capture.take().unwrap().unwrap();
    assert_eq!(delivery.delivery().receipt.unwrap().source.cursor, 3);
}
