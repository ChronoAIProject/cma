use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::native_image_boot_rules::{boot_funded_until, image_boot_effect};
use cma_sandbox_ops::worker::lifecycle::image_update_admission::ImageUpdateRefusal;

verus! {
pub fn check_image_boot_effect_rule(kind: MajorOpKind, phase: OpExecPhase) {
    let effect = image_boot_effect(kind, phase);
    assert(effect == Some(ImageUpdateEffect::StartAnchor) <==> kind is UpdateSandboxImage && phase is FencingRollback); // checks image_boot_effect_rule with check_image_boot_effect_rule in native_image_boot::boot_routes_target_anchor_and_funding
    assert(effect == Some(ImageUpdateEffect::StartTarget) <==> kind is UpdateSandboxImage && phase is Executing);
    let unrelated = image_boot_effect(MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
    assert(unrelated is None);
}

pub fn check_boot_funded_until_rule(observed: Result<Option<u64>, u8>) {
    let result = boot_funded_until(observed);
    assert(result == Err(ImageUpdateRefusal::RetryAfterSeconds(1)) <==> observed is Err); // checks boot_funded_until_rule with check_boot_funded_until_rule in native_image_boot::boot_routes_target_anchor_and_funding
    assert(observed matches Ok(cutoff) ==> result == Ok(cutoff));
    let cutoff = boot_funded_until::<u8>(Ok(Some(47)));
    assert(cutoff == Ok(Some(47)));
}
}
