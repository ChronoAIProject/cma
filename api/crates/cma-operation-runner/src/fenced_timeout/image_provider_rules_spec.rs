use super::context::{operation_resource_frame, target_frame};
use super::image_update_rules::{exact_permit_result, image_boot_ready_result};
use cma_sandbox_domain::{
    lease::{lease_facts, lease_renews_rule},
    runtime_binding::exact_runtime_binding_fields,
};

verus! {

pub open spec fn confirmed_image_launch<P>(observed: Confirmed<Option<P>>) -> Option<P> {
    match observed {
        Confirmed::Applied(permit) | Confirmed::Replayed(permit) => permit,
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

pub open spec fn image_provider_replay_result<P>(
    read: ImageProviderReplayRead<P>,
    step: ImageProviderReplayStep<P>,
) -> bool {
    match read {
        ImageProviderReplayRead::Start(phase) => {
            &&& (phase is Executing ==> step is ReadExecutingTarget)
            &&& (phase is FencingRollback ==> step is ReadAnchorReservation)
        },
        ImageProviderReplayRead::AnchorReservation { present } => {
            &&& (present ==> step is ReadAnchorPermit)
            &&& (!present ==> step is ReadRollbackTarget)
        },
        ImageProviderReplayRead::AnchorPermit(observed) =>
            if let Some(permit) = confirmed_image_launch(observed) {
                step == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Anchor, permit)))
            } else {
                step is ReadRollbackTarget
            },
        ImageProviderReplayRead::TargetPermit(observed) =>
            if let Some(permit) = confirmed_image_launch(observed) {
                step == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Target, permit)))
            } else {
                step == ImageProviderReplayStep::Done(None)
            },
    }
}

pub open spec fn image_provider_replay_scope_result<P>(
    replay: Option<(&str, &P)>,
    expected: &str,
    result: Option<&P>,
) -> bool {
    match replay {
        Some((key, original)) if key@ == expected@ => result == Some(original),
        _ => result is None,
    }
}


pub open spec fn image_takeover_original_result(
    live: Option<&RuntimeBinding>,
    original: &RuntimeBinding,
    admitted: bool,
) -> bool {
    admitted == (live matches Some(binding)
        && exact_runtime_binding_fields(binding) == exact_runtime_binding_fields(original))
}

pub open spec fn image_takeover_source_result(
    live: Option<&RuntimeBinding>,
    suspended: Option<&RuntimeBinding>,
    original: &RuntimeBinding,
    source: ImageTakeoverSource,
) -> bool {
    let exact = exact_runtime_binding_fields(original);
    let live_source = live matches Some(binding)
        && exact_runtime_binding_fields(binding) == exact
        && (binding.boot_id matches Some(boot) && boot@.len() > 0);
    let recovery_source = live is None
        && (suspended matches Some(binding) && exact_runtime_binding_fields(binding) == exact);
    if live_source {
        source is Original
    } else if recovery_source {
        source is ReadRecovery
    } else {
        source is Refused
    }
}

pub open spec fn image_takeover_recovery_result<E>(
    observed: Option<Result<(), E>>,
    admitted: bool,
) -> bool {
    admitted == (observed is Some && observed->0 is Ok)
}

pub open spec fn image_takeover_receiver_result(
    source: bool,
    original: &RuntimeBinding,
    sandbox: &str,
    generation: Option<u64>,
    dispatch: &ImageTakeoverDispatch,
    home: ImageTakeoverHome,
    plan: ImageTakeoverReceiver,
) -> bool {
    let address = source && generation is Some && original.runtime_id@ == dispatch.handle@
        && sandbox@ == dispatch.sandbox@;
    let fresh = !(original.boot_id matches Some(boot) && boot@ == dispatch.boot@);
    let exact_home = home matches ImageTakeoverHome::Observed(Some(identity)) && identity@ == dispatch.home@;
    let eligible = address && exact_home && fresh && generation == Some(dispatch.generation);
    if address && home is Unread {
        plan is ReadHome
    } else if eligible {
        plan is Grant
    } else {
        plan is Refused
    }
}

pub open spec fn image_takeover_original_read_result<P>(
    observed: ImageTakeoverOriginalRead<P>,
    admitted: bool,
) -> bool {
    admitted == (
        observed matches ImageTakeoverOriginalRead::Anchor(None)
        || observed matches ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None))
    )
}

pub open spec fn image_takeover_anchor_result<D>(
    generation: u64,
    anchor: Option<(u64, D)>,
    deadline: Option<D>,
) -> bool {
    if let Some((recorded, held)) = anchor {
        &&& (generation == recorded ==> deadline == Some(held))
        &&& (generation != recorded ==> deadline is None)
    } else {
        deadline is None
    }
}


pub open spec fn image_boot_admission_result<H, P, E>(
    home: Option<Result<H, E>>,
    predecessor: Option<P>,
    phase: OpExecPhase,
    plan: Option<(H, P, ImageProviderReplayLeg)>,
) -> bool {
    if let (Some(Ok(identity)), Some(pin)) = (home, predecessor) {
        let leg = if phase is Executing { ImageProviderReplayLeg::Target } else { ImageProviderReplayLeg::Anchor };
        plan == Some((identity, pin, leg))
    } else {
        plan is None
    }
}

pub open spec fn image_launch_permit_result(
    held: Option<PermitPin>,
    replay: Option<PermitPin>,
    allowed: bool,
) -> bool {
    if let Some(expected) = replay {
        if let Some(confirmed) = held {
            exact_permit_result(confirmed, expected, allowed)
        } else {
            !allowed
        }
    } else {
        allowed
    }
}

pub open spec fn image_boot_observation_result<E>(
    read: ImageBootObservation<E>,
    step: ImageBootStep<E>,
) -> bool {
    match read {
        ImageBootObservation::Handle { requested, returned } => {
            if requested@ == returned@ { step is ReadStatus } else { step is Refused }
        },
        ImageBootObservation::Status { validation, installation_ready, restore_pending, previous_boot, observed_boot } =>
            match validation {
                Err(error) => step == ImageBootStep::InvalidStatus(error),
                Ok(()) => {
                    &&& (step is BindReceiver || step is Refused)
                    &&& image_boot_ready_result(installation_ready, restore_pending, previous_boot, observed_boot, step is BindReceiver)
                },
            },
    }
}


pub open spec fn image_stopped_read_result<P>(read: ImageStoppedRead<P>, step: ImageStoppedStep<P>) -> bool {
    match read {
        ImageStoppedRead::Admission { phase, rollback_generation, target_generation } => {
            if phase is Executing && rollback_generation is Some {
                step == ImageStoppedStep::Done(None)
            } else if rollback_generation == Some(target_generation) {
                step is ReadTarget
            } else {
                step is ReadOriginal
            }
        },
        ImageStoppedRead::Source { observed, rollback } =>
            if let Some(provider) = observed {
                step == ImageStoppedStep::ReadAdmission(provider)
            } else if rollback {
                step is ReadParked
            } else {
                step == ImageStoppedStep::Done(None)
            },
        ImageStoppedRead::Parked(observed) =>
            if let Some(provider) = observed {
                step == ImageStoppedStep::ReadAdmission(provider)
            } else {
                step == ImageStoppedStep::Done(None)
            },
        ImageStoppedRead::Retained { observed, admission_matches } =>
            if admission_matches {
                step == ImageStoppedStep::Done(Some(observed))
            } else {
                step == ImageStoppedStep::Done(None)
            },
    }
}

pub open spec fn image_stopped_identity_result(
    uid: Option<&str>, home: Option<&str>, generation: u64, image: Option<&str>,
    observed: &ImageStoppedIdentity, qualified: bool,
) -> bool {
    qualified == (
        (uid matches Some(uid) && uid@ == observed.uid@)
        && (home matches Some(home) && home@ == observed.home@)
        && generation == observed.generation
        && (image matches Some(image) && image@ == observed.image@)
        && observed.version@.len() > 0
    )
}

pub open spec fn image_physical_stop_result<E>(observed: Result<(), E>, stopped: bool) -> bool {
    stopped == (observed is Ok)
}

pub open spec fn image_rollback_authority_result(
    allocation: bool, operation: &str, origin: u64, generation: u64,
    final_operation: &str, final_origin: u64, final_generation: u64, allowed: bool,
) -> bool {
    allowed == (allocation && operation@ == final_operation@ && origin == final_origin
        && generation == final_generation)
}


pub open spec fn image_reopen_authority_result<C, P>(
    current: Option<C>, pending: Option<P>, attempt: ImageReopenAttempt, ready: Option<(C, i64)>,
) -> bool {
    match ready {
        Some((authority, deadline)) => pending is None && current == Some(authority)
            && (attempt == ImageReopenAttempt::Target(deadline)
                || attempt == ImageReopenAttempt::Rollback(deadline)),
        None => current is None || pending is Some || attempt is Revive,
    }
}

pub open spec fn image_credential_endpoint_view(endpoint: Option<&str>) -> Option<Seq<char>> {
    match endpoint {
        Some(endpoint) => Some(endpoint@),
        None => None,
    }
}

pub open spec fn image_credential_source_view(source: ImageCredentialSource)
    -> (nat, Option<(Seq<char>, Seq<char>, Seq<char>, bool)>, Option<Seq<char>>, Option<Seq<char>>)
{
    match source {
        ImageCredentialSource::Managed => (0, None, None, None),
        ImageCredentialSource::ManagedConnection { service, connection, repository, private_read } =>
            (1, Some((service@, connection@, repository@, private_read)), None, None),
        ImageCredentialSource::Provided { digest } => (2, None, Some(digest@), None),
        ImageCredentialSource::Binding { id, endpoint } =>
            (3, None, Some(id@), image_credential_endpoint_view(endpoint)),
    }
}

pub open spec fn image_credential_authority_view(authority: ImageCredentialAuthority)
    -> (u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>)
{
    (authority.generation, authority.provider_key_id@, authority.provider_state_version,
     authority.issued_at@, authority.expires_at@, authority.grant_fingerprint@)
}

pub open spec fn image_credential_source_matches_result(
    left: ImageCredentialSource,
    right: ImageCredentialSource,
    same: bool,
) -> bool {
    same <==> image_credential_source_view(left) == image_credential_source_view(right)
}

pub open spec fn image_optional_credential_authority_view(
    authority: Option<ImageCredentialAuthority>,
) -> Option<(u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>)> {
    match authority {
        Some(authority) => Some(image_credential_authority_view(authority)),
        None => None,
    }
}

pub open spec fn image_optional_credential_authority_matches_result(
    left: Option<ImageCredentialAuthority>,
    right: Option<ImageCredentialAuthority>,
    same: bool,
) -> bool {
    same <==> image_optional_credential_authority_view(left) == image_optional_credential_authority_view(right)
}

pub open spec fn image_reopen_material_result(read: ImageReopenMaterialRead, step: ImageReopenMaterialStep) -> bool {
    match read {
        ImageReopenMaterialRead::Identity { sandbox, owner, source, authority } =>
            if sandbox.0@ == sandbox.1@ && owner.0@ == owner.1@
                && image_credential_source_view(source.0) == image_credential_source_view(source.1)
                && image_credential_authority_view(authority.0) == image_credential_authority_view(authority.1)
            {
                step is CheckSource
            } else {
                step matches ImageReopenMaterialStep::Done(ready) && !ready
            },
        ImageReopenMaterialRead::Source(valid) =>
            if valid {
                step is CheckConnection
            } else {
                step matches ImageReopenMaterialStep::Done(ready) && !ready
            },
        ImageReopenMaterialRead::Connection(valid) => step == ImageReopenMaterialStep::Done(valid),
    }
}

pub open spec fn image_reopen_lease_result(
    renewed: Option<&ActiveOpLease>,
    participants: &ActiveOpLease,
    now: i64,
    allowed: bool,
) -> bool {
    if let Some(lease) = renewed {
        if now < lease_facts(lease).5 {
            lease_renews_rule(participants, lease, allowed)
        } else {
            !allowed
        }
    } else {
        !allowed
    }
}

pub open spec fn image_reopen_dispatch_result(dispatch: Confirmed<()>, allowed: bool) -> bool {
    !allowed == (dispatch is StaleFence || dispatch is Superseded)
}


pub open spec fn image_reopen_context_result(
    expected: &OperationContext,
    receipt: &OperationContext,
    matched: bool,
) -> bool {
    matched == (
        lease_facts(&expected.lease) == lease_facts(&receipt.lease)
        && expected.sandbox_id.0@ == receipt.sandbox_id.0@
        && operation_resource_frame(&expected.resource) == operation_resource_frame(&receipt.resource)
        && target_frame(&expected.quiescence_target) == target_frame(&receipt.quiescence_target)
        && expected.owner_epoch == receipt.owner_epoch
        && expected.runtime_generation == receipt.runtime_generation
        && expected.attempt == receipt.attempt
    )
}

}
