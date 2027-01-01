use super::subscription_policy::{subscription_account_allowed, subscription_warm_allowed};
use std::{future::Future, pin::Pin, sync::Arc};
use cma_runtime_wire::{agent::AgentSlot, runtime::{RuntimeCredential, RuntimeHandle}};

/// Short-lived native access authority. Renewable OAuth secrets stay in CMA.
#[derive(Debug, Clone)]
pub enum HostedSubscriptionCredential {
    Warm,
    Connected {
        access_token: RuntimeCredential,
        account_id: String,
        plan_type: Option<String>,
    },
}

/// Borrow the original provider source without introducing another boxed future.
pub trait LegacySubscriptionSource: Send + Sync {
    type Error: Send;
    fn credential<'a>(
        &'a self,
        sandbox_id: &'a str,
        runtime: &'a RuntimeHandle,
        agent: &'a AgentSlot,
        force_refresh: bool,
        previous_account: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = Result<HostedSubscriptionCredential, Self::Error>> + Send + 'a>>;
    fn invalid_account() -> Self::Error;
    fn warm_unavailable() -> Self::Error;
}

pub struct HostedSubscriptionBinding<S: ?Sized> {
    pub source: Arc<S>,
    pub sandbox_id: String,
    pub runtime: RuntimeHandle,
    pub agent: AgentSlot,
}

impl<S: ?Sized> Clone for HostedSubscriptionBinding<S> {
    // formal: no decision — Preserve the original source and clone the original binding fields.
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            sandbox_id: self.sandbox_id.clone(),
            runtime: self.runtime.clone(),
            agent: self.agent.clone(),
        }
    }
}

impl<S: LegacySubscriptionSource + ?Sized> HostedSubscriptionBinding<S> {
    // formal: blocked — Preserve subscription request and credential reply custody. | Serde JSON, original typed credential port | Check the actual account boundary, call the original source and select the checked warm or connected reply. | hosted::subscriptions::reply::tests::legacy_binding_preserves_the_original_source_without_an_admitted_port
    pub async fn credential(
        &self,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, S::Error> {
        let force_refresh = params
            .get("forceRefresh")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let previous = params
            .get("previousAccountId")
            .and_then(serde_json::Value::as_str);
        if !subscription_account_allowed(previous.map(str::len)) {
            return Err(S::invalid_account());
        }
        let credential = self
            .source
            .credential(
                &self.sandbox_id,
                &self.runtime,
                &self.agent,
                force_refresh,
                previous,
            )
            .await?;
        Ok(match credential {
            HostedSubscriptionCredential::Warm if subscription_warm_allowed(force_refresh, previous.is_some()) => {
                serde_json::json!({"mode":"warm"})
            }
            HostedSubscriptionCredential::Warm => {
                return Err(S::warm_unavailable())
            }
            HostedSubscriptionCredential::Connected {
                access_token,
                account_id,
                plan_type,
            } => serde_json::json!({
                "mode":"subscription",
                "tokens":{"accessToken":access_token.expose(), "chatgptAccountId":account_id, "chatgptPlanType":plan_type}
            }),
        })
    }
}
