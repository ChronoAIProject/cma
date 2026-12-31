#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_transaction_rules_spec.rs");
use crate::allocated_project_rules::{projection_finish, ProjectCommit};
#[cfg_attr(verus_keep_ghost, verus_spec(returned =>
    ensures measured_transaction_finish_rule(commit, staged, returned)
))]
pub fn measured_transaction_finish<T, E>(
    commit: ProjectCommit<E>,
    staged: T,
) -> Option<Result<T, E>> {
    match projection_finish(commit, true) {
        Some(Ok(_)) => Some(Ok(staged)),
        Some(Err(error)) => Some(Err(error)),
        None => None,
    }
}
