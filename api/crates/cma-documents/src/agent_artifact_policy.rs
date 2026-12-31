//! Replay and read-selection rules for retained Agent artifacts.

use crate::document_artifacts::DocumentError;
use crate::rules::{after_cursor, page_cursor};
use cma_types::resource_access::{ResourceActor, ResourceOwner, ResourceTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_policy_spec.rs");

/// All retained fields that identify the owner and the original resource lineage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactBindingView<'a> {
    pub owner: (bool, &'a str),
    pub sandbox: (&'a str, &'a str),
    pub workspace: (&'a str, &'a str),
    pub worktree: (&'a str, &'a str),
    pub agent: (&'a str, &'a str),
}

/// A stored binding belongs to the exact owner and retained resource lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures artifact_binding_matches_result(stored, requested, result)
))]
pub fn artifact_binding_matches(
    stored: ArtifactBindingView<'_>,
    requested: ArtifactBindingView<'_>,
) -> bool {
    stored.owner.0 == requested.owner.0
        && stored.owner.1 == requested.owner.1
        && stored.sandbox.0 == requested.sandbox.0
        && stored.sandbox.1 == requested.sandbox.1
        && stored.workspace.0 == requested.workspace.0
        && stored.workspace.1 == requested.workspace.1
        && stored.worktree.0 == requested.worktree.0
        && stored.worktree.1 == requested.worktree.1
        && stored.agent.0 == requested.agent.0
        && stored.agent.1 == requested.agent.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ArtifactActorView<'a> {
    Human(&'a str),
    Api(&'a str, Option<&'a str>),
    Trigger(&'a str, &'a str),
    Channel([&'a str; 5]),
}

/// Borrow the original owner subject and distinguish the organization variant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_owner_view_result(owner, result)))]
pub fn artifact_owner_view(owner: &ResourceOwner) -> (bool, &str) {
    match owner {
        ResourceOwner::Person { subject } => (false, subject.as_str()),
        ResourceOwner::Organization { subject } => (true, subject.as_str()),
    }
}

/// Retain the actor tag and the exact payload present in the historical audit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_actor_view_result(actor, result)))]
pub fn artifact_actor_view(actor: &ResourceActor) -> ArtifactActorView<'_> {
    match actor {
        ResourceActor::Human { subject } => ArtifactActorView::Human(subject.as_str()),
        ResourceActor::Api { subject, delegation_id } => ArtifactActorView::Api(
            subject.as_str(),
            match delegation_id {
                Some(delegation) => Some(delegation.as_str()),
                None => None,
            },
        ),
        ResourceActor::Trigger { subject, launch_id } => {
            ArtifactActorView::Trigger(subject.as_str(), launch_id.as_str())
        }
        ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id } => {
            ArtifactActorView::Channel([bridge_id, grant_id, platform, chat_id, sender_id])
        }
    }
}

/// Only an Agent resource target can carry an artifact audit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_audit_target_result(target, result)))]
pub fn artifact_audit_target(target: &ResourceTarget) -> Option<&str> {
    match target {
        ResourceTarget::Agent { agent_id } => Some(agent_id.as_str()),
        _ => None,
    }
}

/// All fields of the historical actor must agree before an artifact may replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures artifact_actor_matches_result(stored, requested, result)
))]
pub fn artifact_actor_matches(
    stored: ArtifactActorView<'_>,
    requested: ArtifactActorView<'_>,
) -> bool {
    use ArtifactActorView::*;
    match (stored, requested) {
        (Human(left), Human(right)) => left == right,
        (Api(left, left_delegation), Api(right, right_delegation)) => {
            left == right
                && match (left_delegation, right_delegation) {
                    (Some(left), Some(right)) => left == right,
                    (None, None) => true,
                    _ => false,
                }
        }
        (Trigger(left, left_launch), Trigger(right, right_launch)) => {
            left == right && left_launch == right_launch
        }
        (Channel(left), Channel(right)) => {
            left[0] == right[0]
                && left[1] == right[1]
                && left[2] == right[2]
                && left[3] == right[3]
                && left[4] == right[4]
        }
        _ => false,
    }
}

/// The retained request fields that must agree on an idempotent replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactReplayFields<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub media_type: &'a str,
    pub content_base64: &'a str,
}

/// The retained identity, custody and actor of an immutable publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactReplayObservation<'a> {
    pub fields: ArtifactReplayFields<'a>,
    pub binding: ArtifactBindingView<'a>,
    pub actor: ArtifactActorView<'a>,
}

/// Rule — Compare both full observations before granting an idempotent replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_replay_observation_result(retained, requested, result)))]
pub fn replay_observed_artifact(
    retained: ArtifactReplayObservation<'_>,
    requested: ArtifactReplayObservation<'_>,
) -> Result<(), DocumentError> {
    validate_artifact_replay(
        retained.fields,
        requested.fields,
        artifact_binding_matches(retained.binding, requested.binding),
        artifact_actor_matches(retained.actor, requested.actor),
    )
}

/// Rule — Replay requires the same binding, actor, artifact ID, name, media type and canonical payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_replay_result(retained, requested, same_binding, same_actor, result)))]
pub fn validate_artifact_replay(
    retained: ArtifactReplayFields<'_>,
    requested: ArtifactReplayFields<'_>,
    same_binding: bool,
    same_actor: bool,
) -> Result<(), DocumentError> {
    if !same_binding
        || retained.id != requested.id
        || retained.name != requested.name
        || retained.media_type != requested.media_type
        || retained.content_base64 != requested.content_base64
        || !same_actor
    {
        return Err(DocumentError::IdempotencyConflict);
    }
    Ok(())
}

/// Rule — A point lookup must return the exact requested artifact under the selected binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_lookup_result(actual_id, requested_id, same_binding, result)))]
pub fn validate_artifact_lookup(
    actual_id: &str,
    requested_id: &str,
    same_binding: bool,
) -> Result<(), DocumentError> {
    if !same_binding || actual_id != requested_id {
        return Err(DocumentError::Corrupt);
    }
    Ok(())
}

/// Rule — The selected artifact and owner must match the actual read request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_artifact_lookup_result(actual_id, requested_id, retained, requested, result)))]
pub fn lookup_bound_artifact(
    actual_id: &str,
    requested_id: &str,
    retained: ArtifactBindingView<'_>,
    requested: ArtifactBindingView<'_>,
) -> Result<(), DocumentError> {
    validate_artifact_lookup(actual_id, requested_id, artifact_binding_matches(retained, requested))
}

/// Rule — Every row, including lookahead, belongs to the selected binding and is strictly after its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_page_row_result(id, previous, same_binding, result)))]
pub fn validate_artifact_page_row(
    id: &str,
    previous: Option<&str>,
    same_binding: bool,
) -> Result<(), DocumentError> {
    if !same_binding {
        return Err(DocumentError::Corrupt);
    }
    if let Some(previous) = previous {
        if !after_cursor(id.as_bytes(), previous.as_bytes()) {
            return Err(DocumentError::Corrupt);
        }
    }
    Ok(())
}

/// Rule — Only a retained row under the requested custody can advance the page cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_artifact_page_row_result(id, previous, retained, requested, result)))]
pub fn advance_bound_artifact_page<'a>(
    id: &'a str,
    previous: Option<&str>,
    retained: ArtifactBindingView<'_>,
    requested: ArtifactBindingView<'_>,
) -> Result<&'a str, DocumentError> {
    validate_artifact_page_row(id, previous, artifact_binding_matches(retained, requested))?;
    Ok(id)
}

/// The checked limit and continuation from the same validated store response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArtifactPageSelection<'a> {
    pub take: usize,
    pub next: Option<&'a str>,
}

/// A failed page check or the original failure from the row's retained audit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArtifactPageReadFailure<E> {
    Corrupt,
    Validation(usize, E),
}

/// Check the length before reading any audit, then validate every row in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall|i: usize| 0 < limit && rows.len() as int <= limit as int + 1 && i < rows.len()
            ==> (#[trigger] validate.requires((i,))
                && crate::agent_artifact_authority::unique_artifact_observation_at(validate, i)),
    ensures artifact_service_page_result(rows@, limit, cursor, requested, validate, result)
))]
pub fn select_artifact_service_page<'a, E, F>(
    rows: &[(&'a str, ArtifactBindingView<'a>)],
    limit: usize,
    cursor: Option<&'a str>,
    requested: ArtifactBindingView<'_>,
    validate: F,
) -> Result<ArtifactPageSelection<'a>, ArtifactPageReadFailure<E>>
where
    F: Fn(usize) -> Result<(), E>,
{
    let continuation = match page_cursor(rows.len(), limit) {
        Ok(index) => index,
        Err(_) => return Err(ArtifactPageReadFailure::Corrupt),
    };
    let mut previous = cursor;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(), 0 < limit, rows.len() as int <= limit as int + 1,
            crate::rules::page_cursor_result(rows.len(), limit, Ok(continuation)),
            previous == artifact_service_previous(rows@, cursor, index as int),
            artifact_service_prefix(rows@, cursor, requested, validate, index),
            forall|i: usize| i < rows.len() ==> #[trigger] validate.requires((i,)),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let audit = validate(index);
        match audit {
            Ok(value) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(audit == Ok(value));
                    assert(validate.ensures((index,), audit));
                }
                let _ = value;
            }
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(audit == Err(error));
                    assert(validate.ensures((index,), audit));
                }
                return Err(ArtifactPageReadFailure::Validation(index, error));
            }
        }
        let (id, retained) = rows[index];
        let accepted = advance_bound_artifact_page(id, previous, retained, requested);
        if accepted.is_err() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!artifact_service_scope(rows@, cursor, requested, index as int));
                assert(exists|i: usize| {
                    &&& i < rows@.len()
                    &&& artifact_service_prefix(rows@, cursor, requested, validate, i)
                    &&& #[trigger] validate.ensures((i,), Ok(()))
                    &&& !artifact_service_scope(rows@, cursor, requested, i as int)
                });
            }
            return Err(ArtifactPageReadFailure::Corrupt);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(artifact_service_scope(rows@, cursor, requested, index as int));
            assert(validate.ensures((index,), Ok(())));
            assert forall|i: usize| i < index + 1 implies
                #[trigger] validate.ensures((i,), Ok(()))
                    && artifact_service_scope(rows@, cursor, requested, i as int) by {
                if i < index {
                    assert(validate.ensures((i,), Ok(())));
                } else {
                    assert(i == index);
                }
            }
        }
        previous = Some(id);
        index += 1;
    }
    let next = match continuation {
        Some(index) => Some(rows[index].0),
        None => None,
    };
    Ok(ArtifactPageSelection {
        take: rows.len().min(limit),
        next,
    })
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn artifact_service_page_checks_length_and_audits_in_order() {
        let requested = ArtifactBindingView {
            owner: (false, "owner"),
            sandbox: ("sandbox", "sandbox-created"),
            workspace: ("workspace", "workspace-created"),
            worktree: ("worktree", "commit"),
            agent: ("agent", "agent-created"),
        };
        let foreign = ArtifactBindingView {
            owner: (true, "owner"),
            ..requested
        };
        let rows = [("art_b", requested), ("art_c", requested)];
        let checked = RefCell::new(Vec::new());
        let validate = |index| {
            checked.borrow_mut().push(index);
            Ok::<(), u8>(())
        };

        assert!(matches!(
            select_artifact_service_page(&rows, 0, None, requested, validate),
            Err(ArtifactPageReadFailure::Corrupt)
        ));
        assert!(checked.borrow().is_empty());

        let page = select_artifact_service_page(&rows, 1, Some("art_a"), requested, validate)
            .ok()
            .unwrap();
        assert_eq!(page.take, 1);
        assert_eq!(page.next, Some("art_b"));
        assert_eq!(*checked.borrow(), [0, 1]);
        checked.borrow_mut().clear();

        let mismatched = [("art_b", foreign), ("art_c", requested)];
        let fail_audit = |index| {
            checked.borrow_mut().push(index);
            Err(9u8)
        };
        assert!(matches!(
            select_artifact_service_page(&mismatched, 1, None, requested, fail_audit),
            Err(ArtifactPageReadFailure::Validation(0, 9))
        ));
        assert_eq!(*checked.borrow(), [0]);
        checked.borrow_mut().clear();

        assert!(matches!(
            select_artifact_service_page(&mismatched, 1, None, requested, validate),
            Err(ArtifactPageReadFailure::Corrupt)
        ));
        assert_eq!(*checked.borrow(), [0]);
    }
}
