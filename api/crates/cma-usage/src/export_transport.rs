//! Raw evidence transport and the four provider evidence routes.

use crate::{
    allocated_outbox::FrozenUsageEvent,
    allocated_transport::{Cursor, Receipt, TransportError},
    completeness_delivery_storage::{CompletenessAttempt, CompletenessReceipt},
    nyxid_http::{NyxIdUsageTransport, UsageTokens},
    nyxid_pagination_rules::{nyxid_continuation, nyxid_page_matches},
    nyxid_response_rules::nyxid_completeness_status,
    nyxid_wire as wire,
};
use reqwest::Method;

#[async_trait::async_trait]
pub trait UsageTransport: Send + Sync {
    async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError>;
    async fn receipt(&self, event_id: &str) -> Result<Option<Receipt>, TransportError>;
    async fn cursor(&self, stream_id: &str) -> Result<Option<Cursor>, TransportError>;

    // formal: no decision — Return the original fixed Unavailable result.
    async fn submit_completeness(
        &self,
        _attempt: &CompletenessAttempt,
    ) -> Result<CompletenessReceipt, TransportError> {
        Err(TransportError::Unavailable)
    }

    // formal: no decision — Return the original fixed Unavailable result.
    async fn completeness_receipt(
        &self,
        _id: &str,
    ) -> Result<Option<CompletenessReceipt>, TransportError> {
        Err(TransportError::Unavailable)
    }
}

// formal: core — Pass the original Serde validation status to the proved completeness response rule. | nyxid_response_rules::nyxid_completeness_status
fn completeness_response(bytes: &[u8]) -> Result<CompletenessReceipt, TransportError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        receipt: CompletenessReceipt,
        validation: serde_json::Value,
    }
    let response: Response = serde_json::from_slice(bytes).map_err(|_| TransportError::Invalid)?;
    if !nyxid_completeness_status(response.validation["status"].as_str()) {
        return Err(TransportError::Invalid);
    }
    Ok(response.receipt)
}

#[async_trait::async_trait]
impl<Tokens: UsageTokens> UsageTransport for NyxIdUsageTransport<Tokens> {
    // formal: core — Send the actual frozen bytes and return only the originally validated event receipt. | allocated_transport_rules::allocated_receipt_decision
    async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
        let bytes = self
            .send(Method::POST, &["usage-events"], Some(&event.payload), &[])
            .await?
            .ok_or(TransportError::Invalid)?;
        let receipt = wire::receipt(&bytes)?;
        receipt.validate(event)?;
        Ok(receipt)
    }

    // formal: core — Use the original receipt route and the proved wire decoder result. | nyxid_cursor_page_rules::nyxid_decode
    async fn receipt(&self, event_id: &str) -> Result<Option<Receipt>, TransportError> {
        self.send(Method::GET, &["usage-receipts", event_id], None, &[])
            .await?
            .map(|bytes| wire::receipt(&bytes))
            .transpose()
    }

    // formal: core — Admit the actual next token and require repeated cursor coordinates before extending the ranges. | nyxid_pagination_rules::nyxid_continuation
    async fn cursor(&self, stream_id: &str) -> Result<Option<Cursor>, TransportError> {
        let Some(bytes) = self.send(Method::GET, &["usage-cursors", stream_id], None, &[]).await?
        else {
            return Ok(None);
        };
        let (mut combined, mut next_page) = wire::cursor(&bytes, stream_id)?;
        let mut seen = Vec::new();
        while let Some(next) = next_page.take() {
            if !nyxid_continuation(&seen, &next) {
                return Err(TransportError::Invalid);
            }
            let bytes = self
                .send(Method::GET, &["usage-cursors", stream_id], None, &[("page", &next)])
                .await?
                .ok_or(TransportError::CursorChanged)?;
            seen.push(next);
            let (page, next) = wire::cursor(&bytes, stream_id)?;
            if !nyxid_page_matches(&combined, &page) {
                return Err(TransportError::CursorChanged);
            }
            combined.missing_ranges.extend(page.missing_ranges);
            next_page = next;
            combined.validate(stream_id)?;
        }
        Ok(Some(combined))
    }

    // formal: core — Bind the decoded receipt to the actual frozen statement attempt. | completeness_delivery_rules::completeness_receipt_custody
    async fn submit_completeness(
        &self,
        attempt: &CompletenessAttempt,
    ) -> Result<CompletenessReceipt, TransportError> {
        let bytes = self
            .send(Method::POST, &["usage-completeness"], Some(&attempt.payload), &[])
            .await?
            .ok_or(TransportError::Invalid)?;
        let receipt = completeness_response(&bytes)?;
        if !receipt.validates(attempt) {
            return Err(TransportError::Conflict);
        }
        Ok(receipt)
    }

    // formal: core — Use the original receipt lookup and validate the returned completeness status. | nyxid_response_rules::nyxid_completeness_status
    async fn completeness_receipt(
        &self,
        id: &str,
    ) -> Result<Option<CompletenessReceipt>, TransportError> {
        self.send(Method::GET, &["usage-completeness", id], None, &[])
            .await?
            .map(|bytes| completeness_response(&bytes))
            .transpose()
    }
}
