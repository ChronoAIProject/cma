use crate::hosted_acp_write::{encode_legacy_acp_frame, FrameEncodingRefusal};
use crate::hosted_acp_write_policy::{
    acp_write_route, first_acp_retirement, retired_acp_prompt, AcpWriteRoute, RetiredAcpWrite,
};

use super::*;
use crate::ingress_budget::diagnostic::text;

impl Bridge {
    // formal: blocked — Forward the original non-prompt frame to the ACP writer. | Tokio sink via send_frame | Attach the original non-prompt classification before choosing the checked writer. | hosted::live::acp::write::tests::legacy_writer_sends_original_conversation_lane_and_bytes
    pub(in crate::hosted::live) async fn send(&self, frame: &serde_json::Value) -> crate::Result<()> {
        self.send_frame(frame, false).await
    }

    // formal: blocked — Send the original frame on its checked write route. | Tokio and ACP socket | Use the observed retired flag and ingress policy before legacy encoding or admitted send. | hosted::live::acp::write::tests::retired_writer_preserves_the_original_typed_refusals
    pub(super) async fn send_frame(
        &self,
        frame: &serde_json::Value,
        prompt: bool,
    ) -> crate::Result<()> {
        match acp_write_route(self.retired.load(Ordering::SeqCst), self.ingress.as_ref()) {
            AcpWriteRoute::Retired => Err(retired_before_write(prompt)),
            AcpWriteRoute::Admitted => self.send_admitted_frame(frame).await,
            AcpWriteRoute::Legacy => {
                let framed = encode_legacy_acp_frame(frame).map_err(|refusal| {
                    AdapterError::Rejected(text(match refusal {
                        FrameEncodingRefusal::Encoding => "ACP frame could not be encoded",
                        FrameEncodingRefusal::TooLarge => "ACP frame exceeds the size limit",
                    }))
                })?;
                self.write_owned(Message::Binary(framed)).await
            }
        }
    }

    // formal: blocked — Close the sink after clearing state on the first retirement. | AtomicBool and Tokio locks | Pass the previous atomic flag to first_acp_retirement, and clear both sets before closing. | hosted::live::acp::write::tests::retired_writer_preserves_the_original_typed_refusals
    pub(in crate::hosted::live) async fn retire(&self) {
        if first_acp_retirement(self.retired.swap(true, Ordering::SeqCst)) {
            self.pending.lock().await.clear();
            self.blocked.lock().await.clear();
            let _ = self.sink.lock().await.close().await;
        }
    }

    // formal: blocked — Mark the link retired and clear its pending and blocked state. | AtomicBool and Tokio locks | Record the original final flag and clear the same two collections. | hosted::live::acp::write::tests::retired_writer_preserves_the_original_typed_refusals
    pub(super) async fn finish(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.pending.lock().await.clear();
        self.blocked.lock().await.clear();
    }
}

// formal: blocked — Materialize the original pre-write AdapterError. | Layer 3 AdapterError and diagnostic text | Use the checked prompt tag to retain the original error class and message. | hosted::live::acp::write::tests::retired_writer_preserves_the_original_typed_refusals
pub(super) fn retired_before_write(prompt: bool) -> AdapterError {
    match retired_acp_prompt(prompt) {
        RetiredAcpWrite::PromptNotWritten => {
            AdapterError::PromptNotWritten(text("conversation link has retired"))
        }
        RetiredAcpWrite::Unavailable => {
            AdapterError::Unavailable(text("conversation link has retired"))
        }
    }
}

#[cfg(test)]
#[path = "acp_write_bridge_tests.rs"]
mod tests;
