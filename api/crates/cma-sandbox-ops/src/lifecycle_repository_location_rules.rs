//! Select the workspace location from the original Agent lifecycle request.

use crate::lifecycle_setup_rules::SetupBehavior;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_repository_location_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LifecycleRepository<'a> {
    pub url: &'a str,
    pub reference: Option<&'a str>,
    pub connection: Option<&'a str>,
    pub operation_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryLocation<'a> {
    Unavailable,
    PublicSnapshot {
        url: &'a str,
        commit: &'a str,
        operation_id: &'a str,
    },
    ConnectedSnapshot {
        url: &'a str,
        reference: Option<&'a str>,
        connection: Option<&'a str>,
    },
    LegacyRepository {
        url: &'a str,
        reference: Option<&'a str>,
    },
    Directory(&'static str),
}

// Rule — A public snapshot needs its original URL, commit and operation. Ordinary snapshots preserve connection and ref, and a remaining Legacy repository keeps its Git location.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_location_rule(behavior, repository, initial_message, operation_id, result)))]
pub fn lifecycle_repository_location<'a>(
    behavior: SetupBehavior,
    repository: Option<LifecycleRepository<'a>>,
    initial_message: bool,
    operation_id: &'a str,
) -> LifecycleRepositoryLocation<'a> {
    use LifecycleRepositoryLocation::*;

    if matches!(behavior, SetupBehavior::PublicRepository) {
        let Some(repository) = repository else {
            return Unavailable;
        };
        let Some(commit) = repository.reference else {
            return Unavailable;
        };
        return PublicSnapshot {
            url: repository.url,
            commit,
            operation_id,
        };
    }
    if let Some(repository) = repository {
        if initial_message || repository.operation_present {
            return ConnectedSnapshot {
                url: repository.url,
                reference: repository.reference,
                connection: repository.connection,
            };
        }
        if matches!(behavior, SetupBehavior::Legacy) {
            return LegacyRepository {
                url: repository.url,
                reference: repository.reference,
            };
        }
    }
    Directory("workspace")
}
