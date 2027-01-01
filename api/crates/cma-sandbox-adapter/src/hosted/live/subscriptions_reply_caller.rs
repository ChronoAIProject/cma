use super::AdmittedSubscriptionBinding;
#[cfg(test)]
use super::HostedSubscriptionCredential;
use crate::hosted::live::{acp::Bridge, retained_json::JsonFrame};
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy,
};
use crate::hosted_subscription_policy::{subscription_delivery, subscription_request_allowed, subscription_custody_refusal,
    subscription_inputs, subscription_refresh, SubscriptionCustody};
use crate::hosted_subscription_reply::borrowed_reply;
use serde_json::Value;

// formal: no decision — Construct the original typed refusal from the supplied phase.
fn invalid(phase: &'static str) -> AdmittedError {
    AdmissionRefusal::InvalidPlan { phase }.into()
}

impl AdmittedSubscriptionBinding {
    // formal: blocked — Admit an actual owned request, then retain the verified source and credential before producing its JSON. | Counted policy, JSON decoder and provider future | Apply request, account, refresh and custody rules to the observed values in the original order. | hosted::live::subscriptions::reply::tests::credential_reply_preserves_warm_rules_and_rejects_bad_identity_before_source
    pub(in crate::hosted::live) fn reply_admitted<'a>(
        &'a self,
        id: &'a Value,
        params: &'a Value,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, JsonFrame>, AdmittedError> {
        if !self.belongs_to(policy) {
            return Err(invalid("subscription binding ownership"));
        }
        let object = params.is_object();
        let call = object.then(|| crate::hosted::live::acp_correlation::valid_call_with_policy(id, true));
        if !subscription_request_allowed(object, call) {
            return Err(invalid("subscription request boundary"));
        }
        let refresh = subscription_refresh(params.get("forceRefresh").and_then(Value::as_bool));
        let previous = params.get("previousAccountId").and_then(Value::as_str);
        if !crate::hosted_subscription_policy::subscription_account_allowed(previous.map(str::len)) {
            return Err(invalid("subscription account boundary"));
        }
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            AllocationPlan::checked("subscription reply operation", &[0])?,
            move |scope| async move {
                let binding = self.value();
                let source = binding.source.credential_admitted(
                    &binding.sandbox_id,
                    &binding.runtime,
                    &binding.agent,
                    refresh,
                    previous,
                    &owned_policy,
                )?;
                if let Some(phase) = subscription_custody_refusal(
                    SubscriptionCustody::Source, source.belongs_to(&owned_policy),
                ) {
                    return Err(invalid(phase));
                }
                let credential = source.await?;
                if let Some(phase) = subscription_custody_refusal(
                    SubscriptionCustody::Credential, credential.belongs_to(&owned_policy),
                ) {
                    return Err(invalid(phase));
                }
                // Borrow the original credential through serialization. The completed
                // JSON tree receives its own admission and custody.
                let reply = borrowed_reply(id, &credential, refresh, previous.is_some())
                    .ok_or_else(|| invalid("warm subscription refresh"))?;
                let prepared = scope
                    .initialize_owned(|| async { JsonFrame::prepare(&reply, Some(&owned_policy)) })
                    .resolve_admitted_result(&owned_policy, IngressClass::Data)
                    .await;
                prepared
            },
        )
    }
}

impl Bridge {
    // formal: blocked — Deliver the observed admitted credential reply or the fixed redacted refusal. | Counted operation and async socket writer | Select the actual binding/parameters and use subscription_delivery with its original reply or fixed code and message. | hosted::live::subscriptions::reply::tests::actual_bridge_keeps_redacted_refusal_under_data_pressure
    pub(in crate::hosted::live) async fn subscription_credential_admitted(
        &self,
        id: &Value,
        params: Option<&Value>,
        policy: &IngressOwnershipPolicy,
    ) {
        let operation = AdmittedOperation::new(
            policy,
            IngressClass::Control,
            AllocationPlan::checked("subscription credential handler", &[0])
                .expect("zero working plan"),
            |_| async {
                let reply = match subscription_inputs(self.subscription.as_ref(), params) {
                    Some((binding, params)) => {
                        match binding.reply_admitted(id, params, policy) {
                            Ok(operation) => operation.await.ok(),
                            Err(_) => None,
                        }
                    }
                    None => None,
                };
                match subscription_delivery(reply) {
                    Ok(reply) => self.send(&reply).await,
                    Err((code, message)) => {
                        self.control_reply(id, || {
                            serde_json::json!({"jsonrpc":"2.0", "id":id, "error":{
                                "code":code, "message":message
                            }})
                        })
                        .await
                    }
                }
            },
        );
        let sent = match operation {
            Ok(operation) => operation.await.map(|_| ()),
            Err(error) => Err(error),
        };
        if sent.is_err() {
            tracing::debug!("subscription credential reply could not be delivered");
        }
    }
}

#[cfg(test)]
#[path = "subscriptions_reply_tests.rs"]
mod tests;
