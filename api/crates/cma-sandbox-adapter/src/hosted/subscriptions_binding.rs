use super::subscription_policy::subscription_deferred_login;
use cma_runtime_wire::{agent::AgentSlot, runtime::RuntimeHandle};
use futures_util::{future::{BoxFuture, Shared}, FutureExt as _};
use std::{future::Future, sync::OnceLock};

pub struct NativeLogin(Shared<BoxFuture<'static, bool>>);

impl NativeLogin {
    // formal: no decision — Retain exactly the original shared boxed confirmation future.
    pub fn new(confirmed: impl Future<Output = bool> + Send + 'static) -> Self {
        Self(confirmed.boxed().shared())
    }

    // formal: blocked — Await the same shared confirmation for every original input. | Futures Shared | Observe the original single completion without re-invoking the provider. | hosted::acp::tests::backpressure_tests::retained_rejoin_tests::subscription_tests::subscription_recovery_holds_new_work_until_native_login_but_allows_stop
    pub async fn confirmed(&self) -> bool {
        self.0.clone().await
    }
}

pub enum SubscriptionBinding<L, A> {
    Legacy(L, OnceLock<NativeLogin>),
    Admitted(A),
}

impl<L, A> SubscriptionBinding<L, A> {
    // formal: no decision — Borrow only the original pending legacy confirmation.
    pub fn input_readiness(&self) -> Option<&NativeLogin> {
        match self {
            Self::Legacy(_, login) => login.get(),
            Self::Admitted(_) => None,
        }
    }

    // formal: blocked — Defer only the original pinned legacy login. | OnceLock and typed binding | Supply the actual binding variant to the checked rule and pass the exact original source and latch. | hosted::acp::tests::backpressure_tests::retained_rejoin_tests::subscription_tests::subscription_recovery_holds_new_work_until_native_login_but_allows_stop
    pub fn deferred_login(&self, pinned_prompt: bool) -> Option<(&L, &OnceLock<NativeLogin>)> {
        if !subscription_deferred_login(pinned_prompt, matches!(self, Self::Legacy(..))) {
            return None;
        }
        match self {
            Self::Legacy(binding, login) => Some((binding, login)),
            Self::Admitted(_) => None,
        }
    }
}

pub struct Binding<S> {
    pub source: S,
    pub sandbox_id: String,
    pub runtime: RuntimeHandle,
    pub agent: AgentSlot,
}

#[async_trait::async_trait]
impl cma_sandbox_contract::conversation_channel::ConversationInputGuard for NativeLogin {
    // formal: blocked — Await the already-held login confirmation. | Futures Shared and typed refusal | Keep the same confirmation future and original refusal text. | hosted_subscription_policy::actual_subscription_binding_preserves_source_admission
    async fn check(&self) -> cma_sandbox_contract::error::Result<()> {
        if self.confirmed().await {
            Ok(())
        } else {
            Err(cma_sandbox_contract::error::AdapterError::Rejected(
                "subscription login was not confirmed".into(),
            ))
        }
    }
}
