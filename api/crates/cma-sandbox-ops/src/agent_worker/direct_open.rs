//! Reuse the original runtime and custody when opening an Agent without a new inspection.
use cma_operation_runner::receiver::startup_lease_is_successor;
use std::future::Future;

use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStore, Agent, Sandbox};
use layer3_adapter::{
    wire::v4::{OpenAgentCompleteRequest, OpenAgentCompleteResponse},
    AdapterError, RuntimeHandle, RuntimeOptions, SandboxAdapter,
};

use super::{
    direct_open_rules::{
        direct_open_handoff, direct_open_hydration, direct_open_retry, DirectOpenHandoff,
        DirectOpenRetry,
    },
    inspection_park,
};
use crate::runtime_attachment::{
    direct_open_runtime, hydrate_bound_runtime, needs_fresh_open_inspection, open_agent_once,
};

type OpenReply = layer3_adapter::Result<OpenAgentCompleteResponse>;

pub struct DirectOpenTarget<'a> {
    pub agent: &'a Agent,
    pub sandbox: &'a Sandbox,
    pub lease: &'a ActiveOpLease,
    pub identity: (u64, &'a str, &'a str),
    pub request: &'a OpenAgentCompleteRequest,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DirectOpenRefusal {
    Superseded,
    UnconfirmedInspection,
}

// formal: blocked — Open on the original bound runtime and confirm successful successor custody only while the original scope remains current. | Adapter and Store futures, Tokio clock and placement callback | direct_open_handoff, direct_open_retry | direct_open::direct_open_preserves_retry_and_handoff_order
pub async fn try_direct_open<Confirm>(
    adapter: &dyn SandboxAdapter,
    store: &dyn SandboxStore,
    deployment: &str,
    target: DirectOpenTarget<'_>,
    options: RuntimeOptions,
    observe: impl FnOnce(tokio::time::Instant, &OpenReply),
    (scope_is_current, confirm): (&(dyn Fn() -> bool + Sync), Confirm),
) -> Result<Option<OpenReply>, DirectOpenRefusal>
where
    Confirm: Future<Output = Result<(), super::support::WorkerFailure>>,
{
    let Some(runtime) = direct_open_runtime(
        adapter,
        deployment,
        store,
        target.sandbox,
        target.identity,
        false,
    )
    .await
    else {
        return Ok(None);
    };
    let takeover = startup_lease_is_successor(&target.lease.observe());
    let started = tokio::time::Instant::now();
    let attempt = open_with_cache_retry(adapter, store, deployment, &target, &runtime, options);
    let reply = if takeover {
        inspection_park::observe(
            target.agent,
            target.sandbox,
            Some(target.lease),
            None,
            attempt,
        )
        .await
    } else {
        attempt.await
    };
    if needs_fresh_open_inspection(&reply) {
        return Ok(None);
    }
    observe(started, &reply);
    let accepted = reply.as_ref().map(|_| ()).map_err(|_| ());
    let first = direct_open_handoff(takeover, accepted, None);
    let handoff = if first == DirectOpenHandoff::ReadScope {
        direct_open_handoff(takeover, accepted, Some(scope_is_current()))
    } else {
        first
    };
    match handoff {
        DirectOpenHandoff::Return => Ok(Some(reply)),
        DirectOpenHandoff::Confirm => {
            confirm
                .await
                .map_err(|_| DirectOpenRefusal::UnconfirmedInspection)?;
            Ok(Some(reply))
        }
        DirectOpenHandoff::Superseded | DirectOpenHandoff::ReadScope => {
            Err(DirectOpenRefusal::Superseded)
        }
    }
}

// formal: blocked — Await the first Open and use its actual cache-miss reply and binding before hydrating. Replay only after successful hydration. | Adapter and Store futures | direct_open_retry | direct_open::direct_open_preserves_retry_and_handoff_order
async fn open_with_cache_retry(
    adapter: &dyn SandboxAdapter,
    store: &dyn SandboxStore,
    deployment: &str,
    target: &DirectOpenTarget<'_>,
    runtime: &RuntimeHandle,
    options: RuntimeOptions,
) -> OpenReply {
    let reply = open_agent_once(adapter, runtime, target.request, options.clone()).await;
    let unavailable = match &reply {
        Err(AdapterError::Unavailable(message)) => Some(message.as_bytes()),
        _ => None,
    };
    let cache_miss = direct_open_hydration(unavailable);
    let binding = target.sandbox.runtime.as_ref();
    if direct_open_retry(cache_miss, binding.is_some(), None) != DirectOpenRetry::Hydrate {
        return reply;
    }
    let Some(binding) = binding else {
        return reply;
    };
    let hydrated =
        hydrate_bound_runtime(adapter, deployment, store, target.sandbox, binding, false)
            .await
            .map_err(|_| ());
    if direct_open_retry(cache_miss, true, Some(hydrated)) == DirectOpenRetry::Replay {
        return open_agent_once(adapter, runtime, target.request, options).await;
    }
    reply
}
