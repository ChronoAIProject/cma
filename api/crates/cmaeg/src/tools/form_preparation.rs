//! One total short deadline includes fresh authorization and every storage access.
use super::{state::owner, ToolsState};
use crate::{
    auth::AgentCaller,
    delivery::intents::{DeliveryOutcome, IntentReceipt},
    whatsapp::forms::{self, service::FormPreparationReceipt},
};
use cmaeg_core::{
    message::OutboundMessage,
    problem::{Problem, ProblemCode},
    seal::{EventRef, EventRefPayload, ReplyAddress},
};
use std::{sync::Arc, time::Duration};

impl ToolsState {
    async fn form_authority(
        &self,
        caller: AgentCaller,
        reference: &EventRef,
    ) -> Result<
        (
            Arc<crate::channels::resolver::ResolvedChannel>,
            EventRefPayload,
        ),
        Problem,
    > {
        let event = reference
            .open(&self.keys, time::OffsetDateTime::now_utc().unix_timestamp())
            .map_err(|e| match e {
                cmaeg_core::seal::OpenError::Expired => {
                    Problem::new(ProblemCode::EventRefExpired, 410, "event_ref_expired")
                }
                _ => Problem::new(ProblemCode::EventRefInvalid, 400, "event_ref_invalid"),
            })?
            .payload;
        let channel = self
            .resolver
            .resolve_current(event.channel_id.as_str())
            .await
            .map_err(|e| e.problem())?;
        owner(
            caller,
            &channel,
            event.consumer.as_ref(),
            "prepareFormReply",
        )?;
        if event.record_id != channel.pointer.record_id
            || !matches!(event.reply, ReplyAddress::Whatsapp { .. })
        {
            return Err(Problem::new(
                ProblemCode::InvalidRequest,
                400,
                "native_whatsapp_form_required",
            ));
        }
        Ok((channel, event))
    }
    pub async fn prepare_form_reply(
        &self,
        caller: AgentCaller,
        reference: &EventRef,
        message: OutboundMessage,
        key: &str,
    ) -> Result<FormPreparationReceipt, Problem> {
        super::validate_reply_key(Some(key))?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let forms = self
                .native_whatsapp_forms
                .as_ref()
                .ok_or_else(unavailable)?;
            let (channel, event) = self.form_authority(caller, reference).await?;
            forms
                .prepare(&channel, &event, &message, key)
                .await
                .map_err(problem)
        })
        .await
        .map_err(|_| {
            Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "whatsapp_form_admission_unconfirmed_retry_same_key",
            )
        })?
    }
    pub async fn read_form_preparation(
        &self,
        caller: AgentCaller,
        reference: &EventRef,
    ) -> Result<FormPreparationReceipt, Problem> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let forms = self
                .native_whatsapp_forms
                .as_ref()
                .ok_or_else(unavailable)?;
            let (channel, event) = self.form_authority(caller, reference).await?;
            forms.status(&channel, &event).await.map_err(problem)
        })
        .await
        .map_err(|_| {
            Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "whatsapp_form_status_unavailable",
            )
        })?
    }
    pub async fn reply_with_preparation(
        &self,
        caller: AgentCaller,
        reference: &EventRef,
        message: OutboundMessage,
        key: Option<&str>,
        selector: Option<&str>,
    ) -> Result<IntentReceipt, Problem> {
        let Some(selector) = selector else {
            return self
                .reply_with_idempotency(caller, reference, message, key)
                .await;
        };
        super::validate_reply_key(key)?;
        let key = key.ok_or_else(|| {
            Problem::new(
                ProblemCode::InvalidRequest,
                400,
                "whatsapp_form_commit_key_required",
            )
        })?;
        if uuid::Uuid::parse_str(selector).is_err() || !forms::compile::requested(&message) {
            return Err(Problem::new(
                ProblemCode::InvalidRequest,
                400,
                "whatsapp_form_preparation_ref_invalid",
            ));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        let timeout = || {
            Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "whatsapp_form_commit_unconfirmed_read_status",
            )
        };
        let forms = self
            .native_whatsapp_forms
            .as_ref()
            .ok_or_else(unavailable)?;
        let (channel, event) =
            tokio::time::timeout_at(deadline, self.form_authority(caller, reference))
                .await
                .map_err(|_| timeout())??;
        if let Some(routed) = &self.routed_replies {
            if let Some(receipt) = routed
                .reply_core(
                    caller,
                    &event,
                    message.clone(),
                    false,
                    Some(key),
                    None,
                    Some((selector, Some(forms), deadline)),
                )
                .await
                .map_err(|error| match error {
                    crate::turns::routed::FormReplyError::Form(error) => problem(error),
                    crate::turns::routed::FormReplyError::Timeout => timeout(),
                    crate::turns::routed::FormReplyError::Routed(error) => {
                        super::routed_reply_error(error)
                    }
                })?
            {
                return Ok(receipt);
            }
        }
        tokio::time::timeout_at(deadline, async {
            let receipt = forms
                .commit(&channel, &event, &message, selector, key, deadline)
                .await
                .map_err(problem)?;
            if matches!(receipt.delivery, DeliveryOutcome::Confirmed { .. }) {
                self.tracker
                    .record_tool_reply(
                        reference.as_str(),
                        event.expires_at,
                        time::OffsetDateTime::now_utc().unix_timestamp(),
                    )
                    .map_err(|_| unavailable())?;
            }
            Ok(receipt)
        })
        .await
        .map_err(|_| timeout())?
    }
}
fn unavailable() -> Problem {
    Problem::new(
        ProblemCode::ProviderUnavailable,
        503,
        "native_whatsapp_forms_unavailable",
    )
}
fn problem(error: forms::Error) -> Problem {
    match error {
        forms::Error::Invalid => {
            Problem::new(ProblemCode::InvalidRequest, 400, "whatsapp_form_invalid")
        }
        forms::Error::Conflict => Problem::new(
            ProblemCode::Conflict,
            409,
            "whatsapp_form_preparation_conflict",
        ),
        forms::Error::Revoked => Problem::new(
            ProblemCode::Forbidden,
            403,
            "whatsapp_form_authority_revoked",
        ),
        forms::Error::Pending => Problem::new(
            ProblemCode::Conflict,
            409,
            "whatsapp_form_preparation_pending",
        ),
        forms::Error::Missing => Problem::new(
            ProblemCode::InvalidRequest,
            404,
            "whatsapp_form_preparation_not_found",
        ),
        forms::Error::Unavailable => unavailable(),
    }
}

#[cfg(test)]
#[path = "form_preparation_tests.rs"]
mod tests;
