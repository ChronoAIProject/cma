//! Bind retained Home permit admission to the original provider and Store records.

use cma_operation_runner::fenced_timeout::Confirmed;
use layer3_adapter::{AdapterError, RuntimeTransitionAction, RuntimeTransitionPermit};

use super::{
    home_transition_rules::{
        retained_transition_read, TransitionPermitResult, TransitionPermitStage,
    },
    image_update_admission::{
        image_launch_permit_current, image_resume_transition_matches, ImageLaunchPermit,
        ImageLaunchPermitRead,
    },
    support::RetainedEffectError,
};

// formal: data — Borrow all six fields of the concrete transition permit.
fn permit_view(permit: &RuntimeTransitionPermit) -> ImageLaunchPermit<'_> {
    let RuntimeTransitionPermit {
        runtime,
        generation,
        controller_uid,
        resource_version,
        operation_id,
        action,
    } = permit;
    ImageLaunchPermit {
        runtime: runtime.as_str(),
        generation: *generation,
        uid: controller_uid,
        revision: resource_version,
        operation: operation_id,
        resume: match action {
            RuntimeTransitionAction::Resume => true,
            RuntimeTransitionAction::Suspend => false,
        },
        predecessor: None,
    }
}

// formal: core — Compare the live scoped replay permit with the original submitted permit exactly. | image_launch_permit_current
pub fn retained_transition_matches(
    expected: &RuntimeTransitionPermit,
    observed: Option<&RuntimeTransitionPermit>,
) -> bool {
    image_launch_permit_current(
        Some(permit_view(expected)),
        ImageLaunchPermitRead::Live(observed.map(permit_view)),
    )
}

// formal: core — Compare the provider's actual controller UID and revision with the stopped source. | image_resume_transition_matches
pub fn retained_stopped_revision_matches(
    permit: &RuntimeTransitionPermit,
    uid: &str,
    revision: &str,
) -> bool {
    image_resume_transition_matches(
        uid,
        revision,
        &permit.controller_uid,
        &permit.resource_version,
    )
}

// formal: blocked — Project the confirmed Store result and carry the matching permit with the original typed refusal. | RuntimeTransitionPermit and RetainedEffectError | retained_transition_read | home_transition::retained_permit_readback_preserves_the_original_dispositions
pub fn retained_transition_readback(
    stage: TransitionPermitStage,
    expected: &RuntimeTransitionPermit,
    observed: Confirmed<Option<RuntimeTransitionPermit>>,
) -> Result<RuntimeTransitionPermit, RetainedEffectError> {
    let view = match &observed {
        Confirmed::Applied(permit) => Confirmed::Applied(permit.as_ref().map(permit_view)),
        Confirmed::Replayed(permit) => Confirmed::Replayed(permit.as_ref().map(permit_view)),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    };
    match retained_transition_read(stage, permit_view(expected), view) {
        TransitionPermitResult::Authorized => match observed {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => Ok(permit),
            _ => Err(RetainedEffectError::CustodyLost),
        },
        TransitionPermitResult::CustodyLost => Err(RetainedEffectError::CustodyLost),
        TransitionPermitResult::MissingAfterReservation => Err(AdapterError::Rejected(
            "retained transition permit is absent after reservation".into(),
        )
        .into()),
    }
}
