//! Synchronous provider-owned reset; the gateway retains no operation state.
use super::{ProviderClient, ProviderError};
use cmaeg_core::ids::{BindingId, ConversationId, ProviderSlug};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConversationReset {
    #[schema(min_length = 1, max_length = 128)]
    pub binding_id: String,
    #[schema(minimum = 1)]
    pub generation: u64,
    #[schema(min_length = 1, max_length = 128)]
    pub conversation_id: String,
    #[schema(minimum = 1)]
    pub incarnation: u64,
    #[schema(min_length = 1, max_length = 128)]
    pub previous_agent_id: String,
    #[schema(min_length = 1, max_length = 128)]
    pub previous_conversation_id: String,
    #[schema(min_length = 1, max_length = 128)]
    pub successor_agent_id: String,
    #[schema(schema_with = reserved_state)]
    pub state: String,
}
fn reserved_state() -> utoipa::openapi::schema::Object {
    utoipa::openapi::schema::ObjectBuilder::new()
        .schema_type(utoipa::openapi::schema::Type::String)
        .enum_values(Some(["reserved"]))
        .build()
}
impl ProviderClient {
    pub async fn reset_conversation(
        &self,
        provider: &ProviderSlug,
        binding: &BindingId,
        conversation: &ConversationId,
        key: &str,
        body: serde_json::Value,
    ) -> Result<ConversationReset, ProviderError> {
        self.request_reset(provider, binding, conversation, key, body, false)
            .await?
            .ok_or_else(|| ProviderError::ResponseMalformed("missing conversation reset".into()))
    }

    pub(crate) async fn recover_conversation_reset(
        &self,
        provider: &ProviderSlug,
        binding: &BindingId,
        conversation: &ConversationId,
        key: &str,
        mut body: serde_json::Value,
    ) -> Result<Option<ConversationReset>, ProviderError> {
        body.as_object_mut()
            .ok_or_else(|| ProviderError::InvalidRequest("invalid conversation reset body".into()))?
            .insert("receipt_only".into(), true.into());
        self.request_reset(provider, binding, conversation, key, body, true)
            .await
    }

    async fn request_reset(
        &self,
        provider: &ProviderSlug,
        binding: &BindingId,
        conversation: &ConversationId,
        key: &str,
        body: serde_json::Value,
        receipt_only: bool,
    ) -> Result<Option<ConversationReset>, ProviderError> {
        let handle = self.handle(provider)?;
        let mut url = handle
            .entry
            .url(
                "conversation",
                &[
                    ("binding_id", binding.as_str()),
                    ("conversation_id", conversation.as_str()),
                ],
            )
            .map_err(|_| ProviderError::InvalidRequest("invalid conversation reset path".into()))?;
        url.path_segments_mut()
            .map_err(|_| ProviderError::InvalidRequest("invalid conversation reset path".into()))?
            .push("resets");
        if url.path()
            != format!("/api/v1/cmaeg/bindings/{binding}/conversations/{conversation}/resets")
        {
            return Err(ProviderError::InvalidRequest(
                "invalid conversation reset path".into(),
            ));
        }
        let expected_agent = body["expected_agent_id"]
            .as_str()
            .filter(|value| !value.is_empty() && value.len() <= 128)
            .ok_or_else(|| ProviderError::InvalidRequest("invalid expected Agent".into()))?;
        let bearer = self.reset_bearer(provider, &url).await?;
        let _permit = super::client::acquire(&handle.inflight).await?;
        let response = handle
            .client
            .post(url)
            .bearer_auth(bearer.as_str())
            .header("idempotency-key", key)
            .json(&body)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|_| {
                ProviderError::Unavailable(
                    "conversation reset response unavailable; retry the same key".into(),
                )
            })?;
        let status = response.status();
        if receipt_only && status == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .map(std::time::Duration::from_secs);
        let bytes = tokio::time::timeout(self.request_timeout, bounded_body(response))
            .await
            .map_err(|_| {
                ProviderError::Unavailable("conversation reset response unavailable".into())
            })??;
        if status != reqwest::StatusCode::OK {
            return Err(reset_response_error(status, retry_after, &bytes));
        }
        let result: ConversationReset = serde_json::from_slice(&bytes)
            .map_err(|_| ProviderError::ResponseMalformed("invalid conversation reset".into()))?;
        if result.binding_id != binding.as_str()
            || result.conversation_id != conversation.as_str()
            || result.generation == 0
            || result.incarnation == 0
            || result.previous_agent_id != expected_agent
            || result.previous_conversation_id.is_empty()
            || result.previous_conversation_id.len() > 128
            || result.successor_agent_id.is_empty()
            || result.successor_agent_id.len() > 128
            || result.successor_agent_id == result.previous_agent_id
            || result.state != "reserved"
        {
            return Err(ProviderError::ResponseMalformed(
                "conversation reset identity mismatch".into(),
            ));
        }
        Ok(Some(result))
    }
}

pub(super) async fn bounded_body(
    mut response: reqwest::Response,
) -> Result<Vec<u8>, ProviderError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ProviderError::Unavailable("conversation reset response unavailable".into()))?
    {
        if bytes.len() + chunk.len() > 16_384 {
            return Err(ProviderError::ResponseMalformed(
                "conversation reset exceeds limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub(super) fn reset_response_error(
    status: reqwest::StatusCode,
    retry_after: Option<std::time::Duration>,
    bytes: &[u8],
) -> ProviderError {
    if status.is_success() {
        return ProviderError::ResponseMalformed("unexpected conversation reset status".into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return ProviderError::Busy { retry_after };
    }
    if !status.is_client_error() {
        return ProviderError::Unavailable(
            "conversation reset unavailable; retry the same key".into(),
        );
    }
    let value: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(_) => {
            return ProviderError::ResponseMalformed("invalid conversation reset problem".into())
        }
    };
    let code = value
        .get("code")
        .or_else(|| value.get("error").and_then(|error| error.get("code")))
        .or_else(|| value.get("type"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("provider_error");
    if status == reqwest::StatusCode::CONFLICT
        && matches!(
            code,
            "stale_response" | "session_busy" | "conversation_in_progress"
        )
    {
        ProviderError::Busy { retry_after }
    } else if status == reqwest::StatusCode::NOT_FOUND && code.contains("conversation") {
        ProviderError::ConversationMissing
    } else {
        ProviderError::Rejected {
            status: status.as_u16(),
            code: code.into(),
        }
    }
}

#[cfg(test)]
#[path = "reset_tests.rs"]
mod tests;
