//! Concrete funding ports and their production assembly.
use crate::{config::SandboxBillingConfig, store::MongoSandboxStore};
use async_trait::async_trait;
use layer2_core::{
    sandbox::Sandbox,
    sandbox_usage::{Allocation, UsageEvent},
    SandboxId,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

#[cfg(test)]
pub(crate) use cma_sandbox_ops::funding::RetainedWindow;
#[cfg(test)]
use cma_sandbox_ops::funding::{generation, maximum_allocation, EvidenceInterval};
use cma_sandbox_ops::funding::{
    EvidenceRequest, FundedRuntime, FundingControl, FundingProvider, FundingQuote, FundingRuntime,
    FundingStateStore, ProviderFundingAdapter, QuoteRequest,
};
pub(crate) use cma_sandbox_ops::funding::{
    FundingError, FundingRenewalWorker, FundingWindow, NoopFundingAdapter, ReserveRequest,
    SandboxBillingState, SandboxFundingAdapter,
};

mod mongo;
mod nyxid;
use nyxid::NyxIdFundingProvider;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::excluded_funding;

#[cfg(test)]
use cma_sandbox_ops::funding_wire_rules::MAX_PROVIDER_RESPONSE_BYTES;

pub(crate) fn production(
    config: Option<SandboxBillingConfig>,
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    deployment: String,
) -> Result<Arc<dyn SandboxFundingAdapter>, String> {
    let Some(config) = config else {
        return Ok(Arc::new(NoopFundingAdapter));
    };
    tracing::info!(producer_id = %config.producer_id, "NyxID Sandbox funding enabled");
    Ok(ProviderFundingAdapter::new(
        NyxIdFundingProvider::new(config)?,
        Arc::new(mongo::MongoFundingStateStore(store.clone())),
        Arc::new(mongo::RuntimeControl {
            store,
            adapter,
            deployment,
        }),
    ))
}
