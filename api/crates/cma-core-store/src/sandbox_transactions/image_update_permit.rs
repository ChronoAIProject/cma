//! The stored permit coordinates for each image update effect.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_contract::runtime::RuntimeTransitionAction;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_permit_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ImageUpdateEffect {
    SuspendOriginal,
    SuspendRollbackSource,
    StartTarget,
    SuspendTarget,
    StartAnchor,
    SuspendAnchor,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PermitDeadline {
    Operation,
    Rollback,
    None,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PermitRoute {
    pub action: RuntimeTransitionAction,
    pub key: &'static str,
    pub field: &'static str,
    pub phase: OpExecPhase,
    pub deadline: PermitDeadline,
}

impl ImageUpdateEffect {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_route_result(self, result)))]
    pub fn route(self) -> PermitRoute {
        use ImageUpdateEffect::*;
        use OpExecPhase::{Executing, FencingRollback};
        use PermitDeadline::{None, Operation, Rollback};
        use RuntimeTransitionAction::{Resume, Suspend};

        let (action, key, field, phase, deadline) = match self {
            SuspendOriginal => (
                Suspend,
                "update.suspend_original",
                "op_image_update_suspend_original",
                Executing,
                Operation,
            ),
            SuspendRollbackSource => (
                Suspend,
                "update.rollback_suspend_source",
                "op_image_update_suspend_rollback_source",
                FencingRollback,
                None,
            ),
            StartTarget => (
                Resume,
                "update.start_target",
                "op_image_update_start_target",
                Executing,
                Operation,
            ),
            SuspendTarget => (
                Suspend,
                "update.suspend_target",
                "op_image_update_suspend_target",
                FencingRollback,
                None,
            ),
            StartAnchor => (
                Resume,
                "update.start_anchor",
                "op_image_update_start_anchor",
                FencingRollback,
                Rollback,
            ),
            SuspendAnchor => (
                Suspend,
                "update.suspend_anchor",
                "op_image_update_suspend_anchor",
                FencingRollback,
                None,
            ),
        };
        PermitRoute {
            action,
            key,
            field,
            phase,
            deadline,
        }
    }

    /// Name the fields whose presence would close refresh for this effect.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_refresh_fields_result(self, runtime_present, recovery, result)))]
    pub fn refresh_fields(
        self,
        runtime_present: bool,
        recovery: Option<(bool, bool)>,
    ) -> Option<RefreshFields> {
        use ImageUpdateEffect::*;

        let anchor = StartAnchor.route().field;
        match self {
            SuspendTarget => Some(RefreshFields {
                first: "op_image_update_rollback",
                second: anchor,
            }),
            SuspendOriginal | SuspendRollbackSource => {
                if runtime_present || !matches!(recovery, Some((false, true))) {
                    return None;
                }
                Some(RefreshFields {
                    first: StartTarget.route().field,
                    second: anchor,
                })
            }
            _ => None,
        }
    }

    // formal: no decision — Forward the selected provider action.
    pub fn action(self) -> RuntimeTransitionAction {
        self.route().action
    }

    // formal: no decision — Forward the selected operation key.
    pub fn key(self) -> &'static str {
        self.route().key
    }

    // formal: no decision — Forward the selected BSON field.
    pub fn field(self) -> &'static str {
        self.route().field
    }
}

impl PermitRoute {
    /// Rollback may read a launch permit after expiry to close dispatch.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_rollback_read_result(self, phase, result)))]
    pub fn rollback_read_allowed(self, phase: OpExecPhase) -> bool {
        matches!(phase, OpExecPhase::FencingRollback)
            && matches!(self.action, RuntimeTransitionAction::Resume)
    }

    /// Check the operation and phase before accessing the permit row.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_row_access_result(self, kind, phase, for_rollback, result)))]
    pub fn row_access_allowed(
        self,
        kind: MajorOpKind,
        phase: OpExecPhase,
        for_rollback: bool,
    ) -> bool {
        matches!(kind, MajorOpKind::UpdateSandboxImage)
            && (for_rollback
                || match self.phase {
                    OpExecPhase::Executing => matches!(phase, OpExecPhase::Executing),
                    OpExecPhase::FencingRollback => matches!(phase, OpExecPhase::FencingRollback),
                })
    }

    /// Select the server-time cutoff for writes. Rollback reads have no cutoff.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_deadline_result(self, operation, rollback, for_rollback, result)))]
    pub fn enforced_deadline(
        self,
        operation: i64,
        rollback: Option<i64>,
        for_rollback: bool,
    ) -> Option<i64> {
        if for_rollback {
            return None;
        }
        match self.deadline {
            PermitDeadline::Operation => Some(operation),
            PermitDeadline::Rollback => rollback,
            PermitDeadline::None => None,
        }
    }
}

/// Field pair used for both the BSON observation and the replacement filter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefreshFields {
    pub first: &'static str,
    pub second: &'static str,
}

impl RefreshFields {
    /// Keep the same pair only while neither later field has been recorded.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_refresh_open_result(self, first_present, second_present, result)))]
    pub fn without_later_steps(self, first_present: bool, second_present: bool) -> Option<Self> {
        if first_present || second_present {
            None
        } else {
            Some(self)
        }
    }
}

/// Reuse the stored permit for a read or for a matching proposed retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_replay_result(proposal_matches, result)))]
pub fn replay_stored_permit(proposal_matches: Option<bool>) -> bool {
    !matches!(proposal_matches, Some(false))
}

/// Provider transition inputs resolved under the current operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransitionIdentity<'a> {
    pub operation: &'a str,
    pub action: RuntimeTransitionAction,
    pub runtime: &'a str,
    pub generation: u64,
    pub uid: &'a str,
}

/// Check the pinned transition and determine whether its predecessor must be read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_transition_result(expected, observed, version, predecessor, result)))]
pub fn transition_predecessor<'a, T>(
    expected: TransitionIdentity<'_>,
    observed: TransitionIdentity<'_>,
    version: &str,
    predecessor: Option<&'a T>,
) -> Result<Option<&'a T>, ()> {
    let action_matches = match expected.action {
        RuntimeTransitionAction::Suspend => {
            matches!(observed.action, RuntimeTransitionAction::Suspend)
        }
        RuntimeTransitionAction::Resume => {
            matches!(observed.action, RuntimeTransitionAction::Resume)
        }
    };
    if observed.operation != expected.operation
        || !action_matches
        || observed.runtime != expected.runtime
        || observed.generation != expected.generation
        || observed.uid != expected.uid
        || version.is_empty()
    {
        return Err(());
    }
    match (expected.action, predecessor) {
        (RuntimeTransitionAction::Suspend, None) => Ok(None),
        (RuntimeTransitionAction::Resume, Some(source)) => Ok(Some(source)),
        _ => Err(()),
    }
}

/// Provider and Home identity shared by the retained and expected predecessor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PredecessorIdentity<'a> {
    pub uid: &'a str,
    pub version: &'a str,
    pub generation: u64,
    pub home: &'a str,
}

/// Match the original retained predecessor against the admitted image and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_predecessor_result(expected, observed, observed_image, target_generation, target_image, original_image, result)))]
pub fn predecessor_matches(
    expected: PredecessorIdentity<'_>,
    observed: PredecessorIdentity<'_>,
    observed_image: &str,
    target_generation: u64,
    target_image: &str,
    original_image: &str,
) -> bool {
    let image = if expected.generation == target_generation {
        target_image
    } else {
        original_image
    };
    observed.uid == expected.uid
        && observed.version == expected.version
        && observed.generation == expected.generation
        && observed.home == expected.home
        && observed_image == image
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PermitGeneration {
    Original,
    Target,
    StoppedTarget,
    Anchor,
}

impl ImageUpdateEffect {
    /// Identify the exact provider generation that can receive the effect.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_generation_result(self, result)))]
    pub fn generation_source(self) -> PermitGeneration {
        match self {
            Self::SuspendOriginal | Self::SuspendRollbackSource | Self::StartTarget => {
                PermitGeneration::Original
            }
            Self::SuspendTarget => PermitGeneration::Target,
            Self::StartAnchor => PermitGeneration::StoppedTarget,
            Self::SuspendAnchor => PermitGeneration::Anchor,
        }
    }
}

/// The reserved rollback generation must be the immediate successor and have a positive deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_rollback_bounds_result(target, reserved, deadline, result)))]
pub fn rollback_reservation_valid(target: u64, reserved: u64, deadline: i64) -> bool {
    next_rollback_generation(target) == Some(reserved) && deadline > 0
}

/// The identity frozen when the image update was admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageTargetIdentity<'a> {
    pub operation: &'a str,
    pub origin_fence: u64,
    pub runtime: &'a str,
    pub target_generation: u64,
}

/// Verify the target effect's finality against the original admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_target_finality_result(admitted, finality, suspended, original, closed_launch, result)))]
pub fn target_finality_matches(
    admitted: ImageTargetIdentity<'_>,
    finality: ImageTargetIdentity<'_>,
    suspended: u64,
    original: u64,
    closed_launch: bool,
) -> bool {
    finality.operation == admitted.operation
        && finality.origin_fence == admitted.origin_fence
        && finality.runtime == admitted.runtime
        && finality.target_generation == admitted.target_generation
        && (suspended == original || (suspended == admitted.target_generation && closed_launch))
}

/// The current operation and provider generation used to read the admitted target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageTargetCustody<'a> {
    pub operation: &'a str,
    pub origin_fence: u64,
    pub generation: u64,
}

/// Verify the stored target and its rollback image against the original admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_target_read_result(expected, stored, original_image, rollback_image, result)))]
pub fn image_target_read_matches(
    expected: ImageTargetCustody<'_>,
    stored: ImageTargetCustody<'_>,
    original_image: &str,
    rollback_image: Option<&str>,
) -> bool {
    stored.operation == expected.operation
        && stored.origin_fence == expected.origin_fence
        && stored.generation == expected.generation
        && matches!(rollback_image, Some(value) if value == original_image)
}

/// The reserved generation is the target's immediate successor, when representable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_successor_result(target, result)))]
pub fn next_rollback_generation(target: u64) -> Option<u64> {
    target.checked_add(1)
}

/// Reserve part of the lease for cleanup and cap the boot window at 60 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_anchor_deadline_result(now, lease_deadline, result)))]
pub fn anchor_rollback_deadline_ms(now: i64, lease_deadline: i64) -> Option<i64> {
    if now <= 0 || lease_deadline <= 0 {
        return None;
    }
    let max_window_ms = 60_000;
    let cleanup_reserve_ms = 15_000;
    let leg = now.checked_add(max_window_ms)?;
    let budget_cap = if lease_deadline > cleanup_reserve_ms {
        lease_deadline - cleanup_reserve_ms
    } else {
        1
    };
    Some(if leg < budget_cap { leg } else { budget_cap })
}

/// Borrowed representation of the complete persisted launch permit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClosedLaunch<'a> {
    pub identity: TransitionIdentity<'a>,
    pub version: &'a str,
}

/// Require the exact closed launch on both sides, or absence on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_closed_launch_result(stored, closed, result)))]
pub fn closed_launch_matches(
    stored: Option<ClosedLaunch<'_>>,
    closed: Option<ClosedLaunch<'_>>,
) -> bool {
    match (stored, closed) {
        (None, None) => true,
        (Some(stored), Some(closed)) => {
            let stored_action_is_resume =
                matches!(stored.identity.action, RuntimeTransitionAction::Resume);
            let closed_action_is_resume =
                matches!(closed.identity.action, RuntimeTransitionAction::Resume);
            stored.identity.operation == closed.identity.operation
                && stored_action_is_resume == closed_action_is_resume
                && stored.identity.runtime == closed.identity.runtime
                && stored.identity.generation == closed.identity.generation
                && stored.identity.uid == closed.identity.uid
                && stored.version == closed.version
        }
        _ => false,
    }
}

/// Borrow the entire target finality from a retained image rollback row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TargetFinality<'a> {
    pub target: ImageTargetIdentity<'a>,
    pub suspended_generation: u64,
    pub launch: Option<ClosedLaunch<'a>>,
}

/// An idempotent reservation must present the original finality evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_finality_equality_result(stored, expected, result)))]
pub fn same_target_finality(stored: TargetFinality<'_>, expected: TargetFinality<'_>) -> bool {
    stored.target.operation == expected.target.operation
        && stored.target.origin_fence == expected.target.origin_fence
        && stored.target.runtime == expected.target.runtime
        && stored.target.target_generation == expected.target.target_generation
        && stored.suspended_generation == expected.suspended_generation
        && closed_launch_matches(stored.launch, expected.launch)
}

/// All retained data for the anchored rollback reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackLeg<'a> {
    pub finality: TargetFinality<'a>,
    pub generation: u64,
    pub deadline: i64,
}

/// After provider observation, only the exact retained reservation authorizes parking.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_leg_equality_result(current, expected, result)))]
pub fn same_rollback_leg(current: Option<RollbackLeg<'_>>, expected: RollbackLeg<'_>) -> bool {
    matches!(current, Some(stored)
        if stored.generation == expected.generation
            && stored.deadline == expected.deadline
            && same_target_finality(stored.finality, expected.finality))
}

/// Coordinates of a guarded write of image-update quiescence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct QuiescenceWrite<'a> {
    pub sandbox: &'a str,
    pub write_fence: u64,
    pub status: &'static str,
    pub phase: OpExecPhase,
    pub deadline_field: &'static str,
}

/// Admit only the original rotating row in the active image-operation phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_quiescence_filter_result(requested, current, kind, phase, origin, current_origin, write_fence, result)))]
pub fn quiescence_write<'a>(
    requested: &str,
    current: &'a str,
    kind: MajorOpKind,
    phase: OpExecPhase,
    origin: u64,
    current_origin: Option<u64>,
    write_fence: u64,
) -> Option<QuiescenceWrite<'a>> {
    if current != requested
        || !matches!(kind, MajorOpKind::UpdateSandboxImage)
        || !matches!(phase, OpExecPhase::Executing)
        || current_origin != Some(origin)
    {
        return None;
    }
    Some(QuiescenceWrite {
        sandbox: current,
        write_fence,
        status: "rotating",
        phase,
        deadline_field: "$op_lease.deadline_at_ms",
    })
}
