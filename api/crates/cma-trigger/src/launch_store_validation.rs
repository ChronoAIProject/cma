use layer2_core::trigger_domain::{
    Launch, LaunchAdmission, LaunchAuthorityClass, LaunchEvent, LaunchEventKind, LaunchStoreError,
    ServiceConnectionHandoff, TriggerAvailability,
};

use crate::launch_store_validation_rules::{
    check_launch_admission, next_launch_event, ready_observation_lease, same_handoff_identity,
    same_immutable_launch_fields, HandoffIdentity, ImmutableLaunchFields,
    LaunchAdmissionFirstEvent, LaunchAdmissionIdentity, LaunchAdmissionRefusal,
};

// formal: no decision — Construct the retained corrupt Launch store error.
fn corrupt(detail: impl Into<String>) -> LaunchStoreError {
    LaunchStoreError::Corrupt(detail.into())
}

// formal: blocked — Layer 2 defer_worker_launch and full Launch equality | ready_observation_check_result | durable_store_rejects_foreign_ready_work
pub fn is_ready_observation(
    current: &Launch,
    commit: &layer2_core::trigger_domain::LaunchCommit,
) -> bool {
    use layer2_core::trigger_domain::{LaunchState, LaunchWorkStep};
    let Some(lease) = ready_observation_lease(
        current.state == LaunchState::Ready,
        current.work.step == LaunchWorkStep::Finish,
        current.revision,
        commit.expected_revision,
        commit.events.len(),
        current.work.lease.as_ref(),
    ) else {
        return false;
    };
    let mut expected = current.clone();
    expected
        .defer_worker_launch(
            &lease.holder,
            lease.fence,
            commit.launch.work.ready_at.clone(),
            commit.event_at.clone(),
        )
        .is_ok_and(|events| events.is_empty())
        && expected == commit.launch
}

// formal: blocked — Layer 2 Launch::validate and LaunchStoreError string allocation | launch_admission_check_result | durable_admission_preserves_refusal_priority
pub fn admission(admission: &LaunchAdmission) -> Result<(), LaunchStoreError> {
    let launch = &admission.launch;
    let trigger = &admission.trigger;
    launch.validate()?;
    let event = match admission.events.first() {
        Some(LaunchEventKind::Created) => LaunchAdmissionFirstEvent::Created,
        Some(_) => LaunchAdmissionFirstEvent::Other,
        None => LaunchAdmissionFirstEvent::Absent,
    };
    check_launch_admission(
        trigger.availability == TriggerAvailability::Published,
        launch_identity(launch),
        LaunchAdmissionIdentity {
            trigger: trigger.trigger_id.as_str(),
            public: trigger.public_id.as_str(),
            revision: &trigger.revision.digest,
        },
        trigger.revision.content.consent.always_review,
        launch.started_at.is_some(),
        launch.confirmations.len(),
        launch.event_head,
        event,
    )
    .map_err(|error| match error {
        LaunchAdmissionRefusal::Retired => LaunchStoreError::TriggerRetired,
        LaunchAdmissionRefusal::Unavailable => LaunchStoreError::TriggerUnavailable,
        LaunchAdmissionRefusal::Corrupt(detail) => corrupt(detail),
    })
}

// formal: no decision — Borrow the stored identity fields without normalization.
fn launch_identity(launch: &Launch) -> LaunchAdmissionIdentity<'_> {
    LaunchAdmissionIdentity {
        trigger: launch.trigger_id.as_str(),
        public: launch.public_id.as_str(),
        revision: &launch.revision_digest,
    }
}

// formal: no decision — Borrow the scalar fields from one stored Launch.
fn immutable_fields(launch: &Launch) -> ImmutableLaunchFields<'_> {
    ImmutableLaunchFields {
        id: launch.id.as_str(),
        identity: launch_identity(launch),
        owner: launch.owner.as_str(),
        creator_authority: launch.authority == LaunchAuthorityClass::SandboxCreator,
        placement: launch.placement_id.as_ref().map(|id| id.as_str()),
        referrer: launch.referrer_origin.as_deref(),
        input_binding: launch.input_binding_sha256.as_deref(),
        key: &launch.command_key_hash,
        fingerprint: &launch.command_fingerprint,
        created_at: &launch.created_at,
        event_head: launch.event_head,
    }
}

// formal: blocked — Layer 2 aggregate PartialEq and LaunchConfirmation slice prefix | same_immutable_launch_fields_result | durable_updates_preserve_immutable_owner_and_confirmations
pub fn immutable_launch(current: &Launch, changed: &Launch) -> Result<(), LaunchStoreError> {
    if !same_immutable_launch_fields(immutable_fields(current), immutable_fields(changed))
        || current.initiation != changed.initiation
        || current.input_protocol != changed.input_protocol
        || current.trust != changed.trust
        || !changed.confirmations.starts_with(&current.confirmations)
    {
        return Err(corrupt("Launch immutable fields changed"));
    }
    Ok(())
}

// formal: blocked — Construct owned Layer 2 LaunchEvent values and allocate the event vector | next_launch_event_result | durable_events_preserve_order_and_partial_overflow_progress
pub fn append_events(
    launch: &mut Launch,
    kinds: Vec<LaunchEventKind>,
    appended_at: String,
) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    let mut appended = Vec::with_capacity(kinds.len());
    for kind in kinds {
        launch.event_head = next_launch_event(launch.event_head)
            .ok_or_else(|| corrupt("Launch event sequence overflow"))?;
        appended.push(LaunchEvent {
            launch_id: launch.id.clone(),
            seq: launch.event_head,
            appended_at: appended_at.clone(),
            kind,
        });
    }
    Ok(appended)
}

// formal: no decision — Borrow the full persisted handoff identity.
fn handoff_identity(handoff: &ServiceConnectionHandoff) -> HandoffIdentity<'_> {
    HandoffIdentity {
        id: handoff.id.as_str(),
        owner: handoff.owner.as_str(),
        launch: handoff.launch_id.as_str(),
        service: handoff.service_id.as_str(),
        intent: &handoff.intent_id,
        provider_id: &handoff.external_id,
    }
}

// formal: blocked — Construct the owned Layer 2 corrupt error | same_handoff_identity_result | durable_handoff_updates_reject_changed_binding
pub fn immutable_handoff(
    current: &ServiceConnectionHandoff,
    changed: &ServiceConnectionHandoff,
) -> Result<(), LaunchStoreError> {
    if !same_handoff_identity(handoff_identity(current), handoff_identity(changed)) {
        return Err(corrupt("service handoff immutable fields changed"));
    }
    Ok(())
}
