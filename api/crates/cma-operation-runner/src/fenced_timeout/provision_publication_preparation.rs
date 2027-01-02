//! Carry clock, Workspace, and roster observations before Cold publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_publication_preparation_spec.rs");

/// Actual results obtained after the original Bootstrap receipt qualifies.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdPublicationObservation<Time, Workspace, Roster, Error> {
    Time(Result<Time, Error>),
    Workspace(Time, Result<Workspace, Error>),
    Roster(Time, Workspace, Result<Roster, Error>),
}

/// Next preparation effect or the original inputs for the existing writer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdPublicationPreparation<Time, Workspace, Roster, Error> {
    BuildWorkspace(Time),
    BuildRoster(Time, Workspace),
    Commit(Time, Workspace, Roster),
    Refuse(Error),
}

/// Rule — Use the original publication time, then the ready Workspace and exact ordered roster, and stop at the first error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_publication_preparation_result(observed, action)))]
pub fn provision_publication_preparation<Time, Workspace, Roster, Error>(
    observed: ColdPublicationObservation<Time, Workspace, Roster, Error>,
) -> ColdPublicationPreparation<Time, Workspace, Roster, Error> {
    use ColdPublicationObservation as Observation;
    use ColdPublicationPreparation as Action;
    match observed {
        Observation::Time(Ok(at)) => Action::BuildWorkspace(at),
        Observation::Workspace(at, Ok(workspace)) => Action::BuildRoster(at, workspace),
        Observation::Roster(at, workspace, Ok(roster)) => Action::Commit(at, workspace, roster),
        Observation::Time(Err(error))
        | Observation::Workspace(_, Err(error))
        | Observation::Roster(_, _, Err(error)) => Action::Refuse(error),
    }
}
