//! Preserve the admitted boot leg and the original funding result.

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

use crate::worker::lifecycle::image_update_admission::{
    image_boot_leg, ImageUpdateLeg, ImageUpdateRefusal,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_image_boot_rules_spec.rs");

// Rule — Only an executing image update starts its target. Only fencing that update starts its anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures image_boot_effect_rule(kind, phase, effect)))]
pub fn image_boot_effect(kind: MajorOpKind, phase: OpExecPhase) -> Option<ImageUpdateEffect> {
    match image_boot_leg(kind, phase) {
        Some(ImageUpdateLeg::Target) => Some(ImageUpdateEffect::StartTarget),
        Some(ImageUpdateLeg::Rollback) => Some(ImageUpdateEffect::StartAnchor),
        None => None,
    }
}

// Rule — Pass through the exact funded cutoff or retry a failed funding read after one second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures boot_funded_until_rule(funding, result)))]
pub fn boot_funded_until<Error>(
    funding: Result<Option<u64>, Error>,
) -> Result<Option<u64>, ImageUpdateRefusal> {
    match funding {
        Ok(cutoff) => Ok(cutoff),
        Err(_) => Err(ImageUpdateRefusal::RetryAfterSeconds(1)),
    }
}
