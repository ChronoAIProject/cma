use std::future::Future;

use cma_runtime_wire::prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::runtime_status::{RuntimeStatus, RuntimeStatusRequest};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use futures_util::future::BoxFuture;

use super::exchange_policy::retained_home_matches;
use super::runtime_status_policy::{
    prepared_status_scope, runtime_status_home, runtime_status_recheck,
};

pub struct RuntimeStatusTarget<'a, Home> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: Option<&'a Home>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeStatusRefusal {
    MissingHome,
    ChangedTarget,
    UnexpectedRuntimeStatus,
    UnexpectedPreparedAgentStatus,
}

// formal: blocked — Check the retained Home and read the original supervisor status. | Home validation, typed Wire status, provider exchange, and adoption lock | Honor runtime_status_home and the one exact-state recheck plan before and after the status exchange. | hosted_runtime_status::ordinary_status_checks_only_its_home_and_reply
pub async fn inspect_status_with_state<Home, State, Context, E, Exchange>(
    state: &State,
    target: RuntimeStatusTarget<'_, Home>,
    exact: bool,
    context: &Context,
    verify_home: impl for<'a> FnOnce(&'a Context, &'a Home) -> BoxFuture<'a, Result<(), E>>,
    home_identity: impl FnOnce(&Home) -> Result<String, E>,
    require_adopted: impl for<'a> Fn(&'a Context, &'a State) -> BoxFuture<'a, Result<(), E>>,
    exchange: impl FnOnce(RequestFrame) -> Exchange,
    refuse: impl FnOnce(RuntimeStatusRefusal) -> E,
) -> Result<RuntimeStatus, E>
where
    E: From<WireValueError>,
    Exchange: Future<Output = Result<ResponseFrame, E>> + Send,
{
    let home = match runtime_status_home(target.home) {
        Ok(home) => home,
        Err(()) => return Err(refuse(RuntimeStatusRefusal::MissingHome)),
    };
    verify_home(context, home).await?;
    let recheck = runtime_status_recheck(exact, state);
    if let Some(state) = recheck {
        require_adopted(context, state).await?;
    }
    let request = RuntimeStatusRequest {
        sandbox_id: target.sandbox.to_owned(),
        generation: target.generation,
        home_identity: home_identity(home)?,
    };
    let response = exchange(RequestFrame::RuntimeStatus(request.clone())).await?;
    let ResponseFrame::RuntimeStatus(status) = response else {
        return Err(refuse(RuntimeStatusRefusal::UnexpectedRuntimeStatus));
    };
    status.validate_for(&request)?;
    if let Some(state) = recheck {
        require_adopted(context, state).await?;
    }
    Ok(status)
}

// formal: blocked — Read the actual prepared status after exact scope and Home verification. | Wire request and reply, Home validation, provider exchange and adoption lock | Check prepared_status_scope before reading the Home identity and retain both adopted-state rechecks. | hosted_runtime_status::prepared_status_retains_request_scope_and_effect_order
pub async fn inspect_prepared_agent_status<Home, State, Context, E, Exchange>(
    request: &PreparedAgentStatusRequest,
    read_state: impl Future<Output = Result<State, E>>,
    observe: impl for<'a> FnOnce(&'a State) -> RuntimeStatusTarget<'a, Home>,
    home_identity: impl FnOnce(&Home) -> Result<String, E>,
    context: &Context,
    verify_home: impl for<'a> FnOnce(&'a Context, &'a Home) -> BoxFuture<'a, Result<(), E>>,
    require_adopted: impl for<'a> Fn(&'a Context, &'a State) -> BoxFuture<'a, Result<(), E>>,
    exchange: impl FnOnce(RequestFrame) -> Exchange,
    refuse: impl FnOnce(RuntimeStatusRefusal) -> E,
) -> Result<PreparedAgentStatus, E>
where
    E: From<WireValueError>,
    Exchange: Future<Output = Result<ResponseFrame, E>> + Send,
{
    request.validate()?;
    let state = read_state.await?;
    let target = observe(&state);
    let home = match runtime_status_home(target.home) {
        Ok(home) => home,
        Err(()) => return Err(refuse(RuntimeStatusRefusal::MissingHome)),
    };
    if !prepared_status_scope(
        (&request.sandbox_id, request.generation),
        (target.sandbox, target.generation),
    ) || !retained_home_matches(&request.home_identity, &home_identity(home)?)
    {
        return Err(refuse(RuntimeStatusRefusal::ChangedTarget));
    }
    verify_home(context, home).await?;
    require_adopted(context, &state).await?;
    let response = exchange(RequestFrame::PreparedAgentStatus(request.clone())).await?;
    let ResponseFrame::PreparedAgentStatus(status) = response else {
        return Err(refuse(RuntimeStatusRefusal::UnexpectedPreparedAgentStatus));
    };
    status.validate_for(request)?;
    require_adopted(context, &state).await?;
    Ok(status)
}
