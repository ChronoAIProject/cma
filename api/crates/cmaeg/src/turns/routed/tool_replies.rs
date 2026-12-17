use super::{
    delivery_gate::SEND_WINDOW,
    dispatcher::{admission_error, current_target},
    model::delivery_event,
    storage,
    tool_reply_gate::{CancelReply, ReplyGate, ToolContext},
    tool_reply_store::{whatsapp_form::form_reply_keys, Admission, Kind, ReplyStore},
    Authority, ExecutionError, Journal, Phase, TargetState,
};
use crate::{
    auth::AgentCaller,
    channels::resolver::ResolvedChannel,
    delivery::{
        durable::{receipt_for, DeliveryCoordinator},
        intents::{DeliveryOutcome, IntentReceipt, ReplySource},
        wire_keys::WireIdentity,
    },
    ingress::routing_store::{AdmittedPlan, PlanStore, StoredTarget},
    replicas::partition::PartitionFence,
    whatsapp::forms::{self, service::Forms},
};
use cmaeg_core::{
    message::OutboundMessage,
    seal::{EventRefPayload, ReplyAddress},
};
use std::sync::Arc;
use tokio::time::Instant;

pub(crate) enum FormReplyError {
    Form(forms::Error),
    Routed(ExecutionError),
    Timeout,
}
impl From<forms::Error> for FormReplyError {
    fn from(error: forms::Error) -> Self {
        Self::Form(error)
    }
}
impl From<ExecutionError> for FormReplyError {
    fn from(error: ExecutionError) -> Self {
        Self::Routed(error)
    }
}
impl FormReplyError {
    pub(super) fn into_execution_error(self) -> ExecutionError {
        match self {
            Self::Routed(error) => error,
            Self::Timeout => ExecutionError::Uncertain,
            Self::Form(forms::Error::Conflict) => ExecutionError::IdempotencyConflict,
            Self::Form(forms::Error::Revoked) => ExecutionError::AuthorityChanged,
            Self::Form(forms::Error::Pending) => ExecutionError::Busy,
            Self::Form(forms::Error::Invalid | forms::Error::Missing) => ExecutionError::Invalid,
            Self::Form(forms::Error::Unavailable) => ExecutionError::Unavailable,
        }
    }
}

#[derive(Clone)]
pub struct RoutedToolReplies {
    pub(super) plans: PlanStore,
    pub(crate) journal: Journal,
    pub(super) authority: Arc<dyn Authority>,
    pub(super) coordinator: DeliveryCoordinator,
    pub(super) replica_relay: Option<reqwest::Client>,
    pub(crate) whatsapp_forms: Option<Arc<Forms>>,
}
impl RoutedToolReplies {
    /// The sealed original reference is the sole capability. This read returns
    /// no event content and does not acquire or mutate an execution lease.
    pub async fn attest_event(
        &self,
        request: &super::EventAttestationRequest,
    ) -> Result<bool, ExecutionError> {
        super::event_attestation::attest(
            &self.plans,
            &self.journal,
            self.authority.as_ref(),
            request,
        )
        .await
    }

    pub fn new(
        plans: PlanStore,
        journal: Journal,
        authority: Arc<dyn Authority>,
        coordinator: DeliveryCoordinator,
    ) -> Self {
        Self {
            replica_relay: None,
            whatsapp_forms: None,
            plans,
            journal,
            authority,
            coordinator,
        }
    }
    /// None means no durable routed admission exists, preserving the live lane.
    /// Any storage/authority error fails closed rather than falling back to it.
    pub async fn reply(
        &self,
        caller: AgentCaller,
        _channel: &ResolvedChannel,
        event: &EventRefPayload,
        message: OutboundMessage,
        delayed: bool,
    ) -> Result<Option<IntentReceipt>, ExecutionError> {
        self.reply_with_idempotency(caller, _channel, event, message, delayed, None)
            .await
    }
    pub async fn reply_with_idempotency(
        &self,
        caller: AgentCaller,
        _channel: &ResolvedChannel,
        event: &EventRefPayload,
        message: OutboundMessage,
        delayed: bool,
        idempotency_key: Option<&str>,
    ) -> Result<Option<IntentReceipt>, ExecutionError> {
        self.reply_core(caller, event, message, delayed, idempotency_key, None, None)
            .await
            .map_err(FormReplyError::into_execution_error)
    }
    pub(crate) fn requires_retained_binding(&self) -> bool {
        self.journal.partitions.is_some()
    }
    pub(crate) async fn reconcile_whatsapp_form_card(
        &self,
        id: &str,
    ) -> Result<(), ExecutionError> {
        super::tool_reply_store::whatsapp_form::reconcile_card(&self.plans, &self.journal, id).await
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn reply_core(
        &self,
        caller: AgentCaller,
        event: &EventRefPayload,
        message: OutboundMessage,
        delayed: bool,
        idempotency_key: Option<&str>,
        expected: Option<PartitionFence>,
        form: Option<(&str, Option<&Arc<Forms>>, Instant)>,
    ) -> Result<Option<IntentReceipt>, FormReplyError> {
        if form.is_none()
            && message.structured_content.is_some()
            && (delayed || idempotency_key.is_none())
        {
            return Err(ExecutionError::Invalid.into());
        }
        if idempotency_key.is_some_and(|key| {
            key.is_empty() || key.len() > 128 || !key.bytes().all(|byte| (33..=126).contains(&byte))
        }) {
            return Err(ExecutionError::Invalid.into());
        }
        if form.is_some_and(|(sel, _, _)| {
            uuid::Uuid::parse_str(sel).is_err() || !forms::compile::requested(&message)
        }) {
            return Err(ExecutionError::Invalid.into());
        }
        let forms = match form {
            Some((_, forms, _)) => Some(
                forms
                    .or(self.whatsapp_forms.as_ref())
                    .ok_or(forms::Error::Unavailable)?,
            ),
            None => None,
        };
        let Some((plan, target)) =
            resolve_binding_target(&self.plans, &self.journal, event, delayed).await?
        else {
            return if self.journal.partitions.is_some() {
                Err(ExecutionError::Unsupported.into())
            } else {
                Ok(None)
            };
        };
        self.journal.require_reply_open(&plan, &target).await?;
        let current = current_target(self.authority.as_ref(), &plan, &target).await?;
        if caller.consumer(&current).ok().as_ref() != Some(&target.launch.consumer) {
            return Err(ExecutionError::AuthorityChanged.into());
        }
        // Delayed capabilities may outlive original auto-reply authority. Such
        // sends cannot race an automatic reply, whose original expiry is fixed.
        if event.expires_at <= (self.journal.clock)() {
            return if delayed {
                Ok(None)
            } else {
                Err(ExecutionError::Expired.into())
            };
        }
        let Some((execution, _)) = self.journal.read::<TargetState>(&target.id).await? else {
            return Err(ExecutionError::Invalid.into());
        };
        if execution.root != plan.admission_id
            || execution.owner != plan.identity.owner
            || execution.request_hash != plan.request_hash
            || execution.body.is_none()
            || execution.timed_out
            || !matches!(
                execution.phase,
                Phase::Starting | Phase::Accepted { .. } | Phase::Completed { .. } | Phase::Unknown
            )
        {
            return Err(ExecutionError::Invalid.into());
        }
        message.validate().map_err(|_| ExecutionError::Invalid)?;
        // Closed/expired delayed sends are admitted through their separate FIFO
        // effect API. Never fall through to the legacy unfenced send in this mode.
        if delayed && self.journal.partitions.is_some() {
            return Err(ExecutionError::Invalid.into());
        }
        let mut journal = self.journal.clone();
        if let Some(forms) = forms {
            journal
                .whatsapp_flow_cards
                .get_or_insert_with(|| Arc::new(forms.provisioner.cards.clone()));
        }
        let (operation, content_hash) = match form {
            Some((sel, _, _)) => {
                let key = idempotency_key.ok_or(ExecutionError::Invalid)?;
                let (op, hash) = form_reply_keys(&target.id, sel, &forms::hash(&key), &message)?;
                (op, Some(hash))
            }
            None => {
                let op = match idempotency_key {
                    Some(key) => {
                        storage::hash(&storage::bytes(&("reply-operation-v1", &target.id, key))?)
                    }
                    None => storage::hash(&storage::bytes(&(&target.id, &message))?),
                };
                let hash = (idempotency_key.is_some() || self.journal.partitions.is_some())
                    .then(|| storage::bytes(&message).map(|bytes| storage::hash(&bytes)))
                    .transpose()?;
                (op, hash)
            }
        };
        let retained = ReplyStore(journal.clone(), None)
            .replay(&plan, &target, &operation, content_hash.as_deref())
            .await?;
        let retained = if form.is_some() {
            retained.filter(|a| matches!(a, Admission::Replay(_)))
        } else {
            retained
        };
        let partition = if retained.is_none() || expected.is_some() {
            match self.journal.capture_partition(&plan, &target).await {
                Ok(partition) => partition,
                Err(ExecutionError::Busy | ExecutionError::LostLease)
                    if expected.is_none() && self.replica_relay.is_some() =>
                {
                    let sel = form.map(|(sel, _, _)| sel);
                    return self
                        .forward_reply(caller, event, message, idempotency_key, sel, &plan, &target)
                        .await
                        .map(Some)
                        .map_err(Into::into);
                }
                Err(error) => return Err(error.into()),
            }
        } else {
            None
        };
        if let Some(expected) = expected {
            if expected.until_ms <= (self.journal.clock)().saturating_mul(1000)
                || !partition
                    .as_ref()
                    .is_some_and(|token| token.matches(&expected))
            {
                return Err(ExecutionError::LostLease.into());
            }
        }
        let store = ReplyStore(journal, partition);
        let prepared_form = match (form, forms, &retained) {
            (Some((sel, _, deadline)), Some(forms), None) => {
                let key = idempotency_key.ok_or(ExecutionError::Invalid)?;
                let preflight = tokio::time::timeout_at(
                    deadline,
                    forms.preflight(&current, event, &message, sel, key, deadline),
                )
                .await
                .map_err(|_| FormReplyError::Timeout)??;
                match preflight {
                    Ok(attempt) => Some((forms, *attempt, deadline)),
                    Err(receipt) => {
                        if matches!(
                            receipt.delivery,
                            DeliveryOutcome::Confirmed { .. } | DeliveryOutcome::Rejected { .. }
                        ) {
                            super::live_scope::receipt(store.load_reconciled(&plan, &target))
                                .await?;
                        } else if matches!(
                            store
                                .replay(&plan, &target, &operation, content_hash.as_deref())
                                .await?,
                            Some(Admission::Pending)
                        ) {
                            return Err(ExecutionError::Busy.into());
                        }
                        return Ok(Some(receipt));
                    }
                }
            }
            _ => None,
        };
        let wire = idempotency_key
            .is_some()
            .then(|| WireIdentity::new(operation.clone(), Some(plan.admitted_at)));
        let admission = match retained {
            Some(retained) => retained,
            None => match content_hash {
                Some(content_hash) => {
                    store
                        .admit_keyed(&plan, &target, operation, content_hash)
                        .await?
                }
                None => store.admit(&plan, &target, Kind::Tool, operation).await?,
            },
        };
        let mut claim = match admission {
            Admission::Claimed(claim) => claim,
            Admission::Replay(receipt) => return Ok(Some(receipt)),
            Admission::Pending => return Err(ExecutionError::Busy.into()),
            Admission::Unknown => {
                return Ok(Some(receipt_for(DeliveryOutcome::Unknown {
                    reason: "routed_reply_uncertain".into(),
                })))
            }
            Admission::Suppressed => return Err(ExecutionError::Corrupt.into()),
            // The terminal barrier already excludes all automatic replay and
            // unresolved sends. Long-lived reply-target capabilities keep their
            // independent durable receipt path after that barrier.
            Admission::Closed if delayed => return Ok(None),
            Admission::Closed => return Err(ExecutionError::Invalid.into()),
        };
        let clear_form_pending = prepared_form
            .as_ref()
            .map(|(_, attempt, _)| attempt.card_id().to_owned());
        let sync = prepared_form.is_none() && matches!(event.reply, ReplyAddress::Sync { .. });
        let legacy_sync =
            sync && plan.is_compatibility() && self.coordinator.supports_custom_stream();
        let network_only = sync
            && !legacy_sync
            && self.coordinator.supports_custom_stream()
            && current
                .definition
                .reply
                .sinks
                .iter()
                .any(|sink| matches!(sink, cmaeg_core::channel::Sink::ResultWebhook { .. }));
        let result = if sync && !network_only && !legacy_sync {
            receipt_for(DeliveryOutcome::Unsupported)
        } else {
            let scope = super::live_scope::Scope::new(
                store.0.clone(),
                super::live_scope::Capture::reply((*claim).clone()),
            );
            let mut gate = ReplyGate::tool(
                store.clone(),
                &claim,
                ToolContext {
                    authority: self.authority.clone(),
                    plan: plan.clone(),
                    target: target.clone(),
                    channel_version: current.version,
                    caller,
                },
            )
            .with_scope(scope.clone());
            if let Some((_, _, deadline)) = &prepared_form {
                gate = gate.with_deadline(*deadline);
            }
            let cancel = CancelReply(gate.clone());
            let result = if let Some((forms, attempt, deadline)) = prepared_form {
                let sent = scope
                    .run("immediate_tool", async {
                        let sent = tokio::time::timeout_at(
                            deadline,
                            forms.send_prepared(
                                attempt,
                                event,
                                deadline,
                                Some(gate.as_ref()),
                                true,
                            ),
                        )
                        .await
                        .map_err(|_| FormReplyError::Timeout)??;
                        match sent {
                            Some(receipt) => Ok(receipt),
                            None => match gate.check_execution().await {
                                Err(error) => Err(FormReplyError::Routed(error)),
                                Ok(()) => Err(FormReplyError::Routed(ExecutionError::LostLease)),
                            },
                        }
                    })
                    .await??;
                *claim = scope.reply();
                sent
            } else {
                // Ordinary routing proves webhook delivery only. Compatibility
                // preserves the original local tool frame and its webhook sinks.
                let mut addressed = event.clone();
                if network_only {
                    addressed.reply = ReplyAddress::None;
                }
                let result = scope
                    .run(
                        "immediate_tool",
                        tokio::time::timeout(
                            SEND_WINDOW,
                            self.coordinator.reply_for_response(
                                current,
                                addressed,
                                message,
                                gate,
                                None,
                                (ReplySource::Tool, None),
                                wire,
                            ),
                        ),
                    )
                    .await?;
                *claim = scope.reply();
                result.unwrap_or_else(|_| {
                    receipt_for(DeliveryOutcome::Unknown {
                        reason: "delivery_deadline".into(),
                    })
                })
            };
            drop(cancel);
            result
        };
        super::live_scope::receipt(store.finish(&claim, &result)).await?;
        if let (Some(card_id), Some(cards)) = (clear_form_pending, &store.0.whatsapp_flow_cards) {
            if matches!(
                result.delivery,
                DeliveryOutcome::Confirmed { .. } | DeliveryOutcome::Rejected { .. }
            ) {
                let _ = cards.clear_whatsapp_flow_reply_pending(&card_id).await;
            }
        }
        Ok(Some(result))
    }
}

pub(super) async fn resolve_binding_target(
    plans: &PlanStore,
    journal: &Journal,
    event: &EventRefPayload,
    delayed: bool,
) -> Result<Option<(AdmittedPlan, StoredTarget)>, ExecutionError> {
    let Some(binding) = journal.tool_reply_binding(event).await? else {
        return Ok(None);
    };
    let plan = plans
        .load(&binding.identity)
        .await
        .map_err(admission_error)?
        .ok_or(ExecutionError::Corrupt)?;
    if plan.admission_id != binding.root || plan.request_hash != binding.request_hash {
        return Err(ExecutionError::Corrupt);
    }
    let consumer = event
        .consumer
        .clone()
        .unwrap_or_else(cmaeg_core::ids::ConsumerId::default_consumer);
    let target = plan
        .targets
        .iter()
        .find(|target| target.id == binding.target && target.launch.consumer == consumer)
        .ok_or(ExecutionError::Invalid)?
        .clone();
    if !same_event(&delivery_event(&plan, &target), event, delayed) {
        return Err(ExecutionError::Invalid);
    }
    Ok(Some((plan, target)))
}

pub(super) fn same_event(
    expected: &EventRefPayload,
    supplied: &EventRefPayload,
    delayed: bool,
) -> bool {
    let mut expected = expected.clone();
    if delayed {
        if let ReplyAddress::NyxidRelay {
            reply_token,
            reply_token_expires_at,
            ..
        } = &mut expected.reply
        {
            *reply_token = cmaeg_core::channel::Secret::new("");
            *reply_token_expires_at = 1;
        }
    }
    &expected == supplied
}
