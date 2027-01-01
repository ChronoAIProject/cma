//! Keep relay-loss diagnostics on the original two request routes.

use crate::hosted::provider_endpoint_policy::{mutation_path, ProviderMutationRoute};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("witness_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WitnessRoute {
    Workspace,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures witness_route_rule(post, path, route)))]
pub fn witness_route(post: bool, path: &str) -> Option<WitnessRoute> {
    if !post {
        None
    } else if path == mutation_path(ProviderMutationRoute::InitializeWorkspace).0 {
        Some(WitnessRoute::Workspace)
    } else if path == mutation_path(ProviderMutationRoute::OpenComplete).0 {
        Some(WitnessRoute::Agent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures witness_scope_rule(route, workspace, agent, id)))]
pub fn witness_scope<'a>(
    route: WitnessRoute,
    workspace: Option<&'a str>,
    agent: Option<&'a str>,
) -> Option<&'a str> {
    match route {
        WitnessRoute::Workspace => workspace,
        WitnessRoute::Agent => agent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayFailure {
    ConnectionReset,
    UnexpectedEof,
    IncompleteResponse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayIoCause {
    Reset,
    Eof,
    BrokenPipe,
    Aborted,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayTrace {
    Finish(Option<RelayFailure>),
    Scan(Option<RelayFailure>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures relay_cause_step_rule(previous, hyper, io, next)))]
pub fn relay_cause_step(
    previous: Option<RelayFailure>,
    hyper: Option<(bool, bool, bool, bool)>,
    io: RelayIoCause,
) -> RelayTrace {
    let mut seen = previous;
    if let Some((timeout, parse, user, incomplete)) = hyper {
        if timeout || parse || user {
            return RelayTrace::Finish(None);
        }
        if incomplete && seen.is_none() {
            seen = Some(RelayFailure::IncompleteResponse);
        }
    }
    match io {
        RelayIoCause::Reset => RelayTrace::Finish(Some(RelayFailure::ConnectionReset)),
        RelayIoCause::Eof => RelayTrace::Scan(Some(RelayFailure::UnexpectedEof)),
        RelayIoCause::BrokenPipe | RelayIoCause::Aborted => RelayTrace::Scan(match seen {
            Some(failure) => Some(failure),
            None => Some(RelayFailure::IncompleteResponse),
        }),
        RelayIoCause::Other => RelayTrace::Scan(seen),
    }
}
