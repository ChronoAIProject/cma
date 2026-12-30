//! Project the original prepared-runtime member for rollback; actual provider finality remains at the authorized store and adapter boundary.
use layer2_core::sandbox::Sandbox;
use layer3_adapter::agent_sandbox::NativePoolMember;

/// The admitted member from the qualified prepared Home: its native origin
/// must name exactly the assigned Claim and the bound member.
// formal: core — Project exact legacy assigned Claim and Home origin identity before constructing the original provider member | worker::authority_rules::prepared_member
pub fn admitted_member(parent: &Sandbox) -> Option<NativePoolMember> {
    let home = parent.lifecycle.home.as_deref()?;
    let claim = home.retained_native_claim()?;
    let origin = home.receipt.as_ref()?.native_authority.as_deref()?;
    let name = claim.sandbox_name.clone()?;
    if !super::authority_rules::prepared_member(
        &origin.claim.uid,
        &claim.uid,
        &origin.claim.name,
        &claim.name,
        origin.claim.sandbox_name.as_deref(),
        &name,
    ) {
        return None;
    }
    Some(NativePoolMember::new(
        name,
        origin.sandbox_uid.clone(),
        Some(origin.pvc_uid.clone()),
    ))
}
