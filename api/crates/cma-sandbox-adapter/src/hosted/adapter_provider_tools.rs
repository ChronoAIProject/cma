use std::future::Future;

use cma_runtime_wire::agent::AgentOpenRequest;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::tool_proxy::{ToolProxyRequest, ToolProxyStatus};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use futures_util::future::BoxFuture;

use super::provider_tool_policy::{
    provider_tool_input, provider_tool_scope_matches, ProviderToolScope,
};

pub enum ProviderToolRefusal {
    ChangedScope,
    UnexpectedReply,
}

// formal: blocked — Resolve the trusted tool binding and obtain its original supervisor observation. | Provider binding source, retained state and supervisor exchange | Check the actual binding and retained request scope before sending the exact original ToolProxyStatus request. | hosted_provider_tools::tool_resolution_checks_scope_before_exchange
pub async fn resolve_provider_tools<Source, Binding, E, ReadState, Exchange>(
    source: Option<&Source>,
    request: (&RuntimeHandle, &AgentOpenRequest, u64),
    resolve: impl for<'a> FnOnce(
        &'a Source,
        &'a RuntimeHandle,
        &'a AgentOpenRequest,
        u64,
    ) -> BoxFuture<'a, Result<Option<Binding>, E>>,
    binding_scope: impl for<'a> FnOnce(
        &'a Binding,
    ) -> (
        &'a RuntimeHandle,
        &'a AgentOpenRequest,
        u64,
        &'a ToolProxyRequest,
    ),
    read_state: impl FnOnce() -> ReadState,
    exchange: impl FnOnce(RequestFrame) -> Exchange,
    observe: impl FnOnce(&mut Binding, ToolProxyStatus) -> Result<(), E>,
    refuse: impl FnOnce(ProviderToolRefusal) -> E,
) -> Result<Option<Binding>, E>
where
    Source: ?Sized,
    ReadState: Future<Output = Result<(String, u64), E>>,
    Exchange: Future<Output = Result<ResponseFrame, E>>,
{
    let Ok(source) = provider_tool_input(source) else {
        return Ok(None);
    };
    let (runtime, agent, fence) = request;
    let Ok(mut binding) = provider_tool_input(resolve(source, runtime, agent, fence).await?) else {
        return Ok(None);
    };
    let (bound_runtime, bound_request, bound_fence, proxy) = binding_scope(&binding);
    let (sandbox, generation) = read_state().await?;
    if !provider_tool_scope_matches(
        ProviderToolScope {
            runtime: bound_runtime.as_str(),
            request: bound_request,
            fence: bound_fence,
            sandbox: &proxy.sandbox_id,
            generation: proxy.generation,
        },
        ProviderToolScope {
            runtime: runtime.as_str(),
            request: agent,
            fence,
            sandbox: &sandbox,
            generation,
        },
    ) {
        return Err(refuse(ProviderToolRefusal::ChangedScope));
    }
    let ResponseFrame::ToolProxyStatus(status) =
        exchange(RequestFrame::ToolProxyStatus(proxy.clone())).await?
    else {
        return Err(refuse(ProviderToolRefusal::UnexpectedReply));
    };
    observe(&mut binding, status)?;
    Ok(Some(binding))
}
