//! RPC response deadlines advance only when startup output is durably acknowledged.
use crate::acp_calls as native;
use std::time::{Duration, Instant};

use super::{Bridge, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE, SIGN_IN_DEADLINE};
use crate::hosted::live::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::make;
use crate::AdapterError;

struct RetainedLoad<'a>(&'a super::progress::ProgressSender<Option<tokio::time::Instant>>);

impl Drop for RetainedLoad<'_> {
    // formal: no decision — Clear the history watch by replacing its single value with None.
    fn drop(&mut self) {
        self.0.send_replace(None);
    }
}

impl Bridge {
    // formal: blocked — Account for serialized request storage through the reply wait. | Serde serialization with an optional ingress reservation | Acquire the work permit before parameter conversion and retain it on the original call future until completion or cancellation. | hosted::live::acp::ingress::context_tests::cancelling_history_load_disarms_its_deadline_but_keeps_the_written_call
    pub(in crate::hosted::live) async fn call_prepared(
        &self,
        method: &str,
        params: &(impl serde::Serialize + Sync),
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let (_storage, params) = self.prepare_call(params)?;
        self.call_within(method, params, deadline).await
    }

    // formal: blocked — Preserve the structured reply to distinguish refusal from a lost RPC. | Serde JSON and Tokio ACP transport | Hold request storage through the original structured frame wait. | hosted::live::acp::tests::settings_tests::rejected_model_has_no_configuration_effect_and_keeps_writer_usable
    pub(in crate::hosted::live) async fn call_prepared_frame(
        &self,
        method: &str,
        params: &(impl serde::Serialize + Sync),
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let (_storage, params) = self.prepare_call(params)?;
        self.call_frame_within(method, params, deadline).await
    }

    // formal: blocked — Charge the actual serialized payload under the original ingress owner. | Serde JSON and allocation reservation | Finish admission before serialization and return both owners to the RPC caller. | hosted::live::acp::ingress::allocation_tests::isolated_typed_allocation_contract
    fn prepare_call(
        &self,
        params: &impl serde::Serialize,
    ) -> crate::Result<(
        Option<crate::ingress_budget::ReservationBundle>,
        serde_json::Value,
    )> {
        let storage = super::ingress::identity::json_storage(self.ingress.as_ref(), params)?;
        let params = serde_json::to_value(params).map_err(|_| {
            make(
                AdapterError::Rejected,
                format_args!("runtime request could not be prepared"),
            )
        })?;
        Ok((storage, params))
    }

    // formal: blocked — Arm history recovery only for this session load. | Tokio watch sender and cancellation guard | Set the absolute deadline before dispatching session/load with the history idle deadline. Drop the guard on every exit. | hosted::live::acp::ingress::context_tests::cancelling_history_load_disarms_its_deadline_but_keeps_the_written_call
    pub(in crate::hosted::live) async fn load_retained_session(
        &self,
        params: serde_json::Value,
    ) -> crate::Result<JsonFrame> {
        self.retained_history_deadline
            .send_replace(Some(tokio::time::Instant::now() + SIGN_IN_DEADLINE));
        let _loading = RetainedLoad(&self.retained_history_deadline);
        self.call_within("session/load", params, RETAINED_HISTORY_IDLE_DEADLINE)
            .await
    }

    // formal: blocked — Arm the same history deadline across request preparation and the reply wait. | Tokio watch sender and Serde parameter ownership | Charge the borrowed request through call_prepared and always disarm the watch when the future drops. | hosted::live::acp::ingress::context_tests::cancelling_history_load_disarms_its_deadline_but_keeps_the_written_call
    pub(in crate::hosted::live) async fn load_retained_prepared(
        &self,
        params: &(impl serde::Serialize + Sync),
    ) -> crate::Result<JsonFrame> {
        self.retained_history_deadline
            .send_replace(Some(tokio::time::Instant::now() + SIGN_IN_DEADLINE));
        let _loading = RetainedLoad(&self.retained_history_deadline);
        self.call_prepared("session/load", params, RETAINED_HISTORY_IDLE_DEADLINE)
            .await
    }

    // formal: blocked — Run an ordinary request under its normal deadline. | Tokio bridge request future | Forward the original method and parameters with CALL_DEADLINE, preserving the distinct history route. | hosted::live::acp::tests::recovery_deadline_tests::resumed_control_calls_retain_the_ordinary_rpc_deadline
    pub(in crate::hosted::live) async fn call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> crate::Result<JsonFrame> {
        self.call_within(method, params, CALL_DEADLINE).await
    }

    // formal: blocked — Interpret only a completed owned response. | Timed frame and owned diagnostic conversion | Retain the method through the original frame wait and pass the same response to rpc_result on success. | hosted::live::acp::ingress::error_tests::rpc_timeout_error_keeps_custody_after_bridge_and_operation_drop
    pub(in crate::hosted::live) async fn call_within(
        &self,
        method: &str,
        params: serde_json::Value,
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let frame = self.call_frame_within(method, params, deadline).await?;
        rpc_result(method, frame)
    }

    /// Keep structured errors available for provider-proved handshake outcomes.
    // formal: blocked — Bound the whole call even while durable progress renews the idle limit. | Tokio timers, progress observer, RPC sender and trace clock | Consult follows_output before registration, retain the absolute sign-in timeout and preserve the lost, unanswered and stalled refusal classes. | hosted::live::acp::tests::recovery_deadline_tests::recovery_ack_progress_renews_idle_but_keeps_the_absolute_call_bound
    pub(in crate::hosted::live) async fn call_frame_within(
        &self,
        method: &str,
        params: serde_json::Value,
        deadline: Duration,
    ) -> crate::Result<JsonFrame> {
        let progress = if native::follows_output(method) {
            self.output_observation().await
        } else {
            None
        };
        let waiting = self.begin(method, params).await?;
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
            let lost = |_: ()| {
                make(
                    AdapterError::Unavailable,
                    format_args!("{method} lost its answer"),
                )
            };
            native::wait(waiting, deadline, progress)
            .await
            .map_err(|error| match error {
                native::WaitError::Lost => lost(()),
                native::WaitError::Unanswered => make(
                    AdapterError::Unavailable,
                    format_args!("{method} was never answered"),
                ),
                native::WaitError::Stalled => make(
                    AdapterError::Unavailable,
                    format_args!("{method} made no durable output progress"),
                ),
            })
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

// formal: blocked — Keep the charged JSON frame or its original provider refusal. | Serde reply and typed diagnostic ownership | Pass the original frame to acp_calls::result and retain its allocation through method-specific error rendering. | hosted::live::acp::calls::error_tests::isolated_rpc_error_formatting_precedes_construction_and_retains_the_result
pub(in crate::hosted::live) fn rpc_result(method: &str, frame: JsonFrame) -> crate::Result<JsonFrame> {
    native::result(
        frame,
        |error| make(AdapterError::Rejected, format_args!("{method}: {error}")),
        JsonFrame::into_result,
    )
}

#[cfg(test)]
#[path = "acp_error_tests.rs"]
mod error_tests;

#[cfg(test)]
#[tokio::test]
async fn first_retained_output_must_match_ready() {
    use super::{ingress::fixture::fixture, output::HEADER_BYTES};
    use crate::hosted::live::update_relay::UpdateRelay;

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
