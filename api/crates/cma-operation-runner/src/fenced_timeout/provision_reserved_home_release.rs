//! Qualify the exact release witness for an ordinary reserved Home.

use cma_sandbox_contract::released_runtime::ReleasedRuntime;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_reserved_home_release_spec.rs");

/// Observations on the ordinary reservation path, in serving order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReservedHomeObservation<'a, Home, Source, Canary, Error, Stale> {
    Start {
        has_home: bool,
        request: Home,
    },
    Placement(Home, Result<(), Error>),
    Reserved {
        home: Result<Home, Error>,
        requires_current: bool,
        canary: Option<&'a Canary>,
        source: Option<&'a Source>,
        release: Option<&'a ReleasedRuntime>,
    },
    Current {
        home: Home,
        source: &'a Source,
        release: &'a ReleasedRuntime,
        result: Result<(), Stale>,
    },
}

/// The next effect or the original refusal on the reservation path.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReservedHomeAction<'a, Home, Source, Error> {
    Keep,
    CheckPlacement(Home),
    Reserve(Home),
    CheckCurrent(Home, &'a Source, &'a ReleasedRuntime),
    Refresh(&'a Source),
    Save(Home, Option<&'a ReleasedRuntime>),
    Refuse(Error),
}

/// Rule — Check placement before reserving, refresh a stale release before retry, and save only the original qualified release witness.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_reserved_home_release_result(observed, action)))]
pub fn provision_reserved_home_release<'a, Home, Source, Canary, Error, Stale>(
    observed: ReservedHomeObservation<'a, Home, Source, Canary, Error, Stale>,
) -> ReservedHomeAction<'a, Home, Source, Error> {
    use ReservedHomeAction as Action;
    use ReservedHomeObservation as Observation;

    match observed {
        Observation::Start { has_home: true, .. } => Action::Keep,
        Observation::Start { request, .. } => Action::CheckPlacement(request),
        Observation::Placement(request, Ok(())) => Action::Reserve(request),
        Observation::Reserved {
            home: Ok(home),
            requires_current: true,
            canary: None,
            source: Some(source),
            release: Some(release),
        } => Action::CheckCurrent(home, source, release),
        Observation::Reserved { home: Ok(home), .. } => Action::Save(home, None),
        Observation::Current {
            home,
            release,
            result: Ok(()),
            ..
        } => Action::Save(home, Some(release)),
        Observation::Current {
            source,
            result: Err(_),
            ..
        } => Action::Refresh(source),
        Observation::Placement(_, Err(error))
        | Observation::Reserved {
            home: Err(error), ..
        } => Action::Refuse(error),
    }
}
