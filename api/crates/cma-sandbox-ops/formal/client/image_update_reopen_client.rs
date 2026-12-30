use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::ImageUpdateLeg,
    image_update_reopen::{image_reopen_authority, image_reopen_deadline, image_reopen_live_custody, image_reopen_publication_allowed, image_update_boot_ready},
    reopen_rules::ReopenAttempt,
};
use vstd::prelude::*;

verus! {

pub fn check_image_reopen_publication_rule(leg: ImageUpdateLeg, attempt: ReopenAttempt) {
    let allowed = image_reopen_publication_allowed(leg, attempt);
    assert(allowed ==> !(attempt is Revive)); // checks image_reopen_publication_rule with image_update_reopen_client::check_image_reopen_publication_rule in image_update_reopen::reopen_receipt_must_match_the_publication_leg
    assert(allowed && leg is Target ==> attempt is UpdateTarget);
    assert(allowed && leg is Rollback ==> attempt is UpdateRollback);
    let target = image_reopen_publication_allowed(ImageUpdateLeg::Target, ReopenAttempt::UpdateTarget);
    let anchor = ReopenAttempt::UpdateRollback { deadline_at_ms: 17 };
    let rollback = image_reopen_publication_allowed(ImageUpdateLeg::Rollback, anchor);
    let wrong_leg = image_reopen_publication_allowed(ImageUpdateLeg::Target, anchor);
    let revive = image_reopen_publication_allowed(ImageUpdateLeg::Rollback, ReopenAttempt::Revive);
    assert(target && rollback && !wrong_leg && !revive);
}

pub fn check_image_reopen_authority_rule(current: Option<u64>, pending: bool) {
    let authority = image_reopen_authority(current, pending);
    assert(pending ==> authority.is_none()); // checks image_reopen_authority_rule with image_update_reopen_client::check_image_reopen_authority_rule in image_update_reopen::only_the_current_credential_can_reopen
    assert(!pending ==> authority == current);
    let current = image_reopen_authority(Some(13u64), false);
    let pending = image_reopen_authority(Some(13u64), true);
    assert(current == Some(13u64));
    assert(pending.is_none());
}

pub fn check_image_reopen_deadline_rule(operation: i64, rollback: i64) {
    let target = image_reopen_deadline(ReopenAttempt::UpdateTarget, operation, false, None);
    let rollback_leg = image_reopen_deadline(ReopenAttempt::UpdateRollback { deadline_at_ms: rollback }, operation, false, None);
    assert(target == Some(operation));
    assert(rollback_leg == Some(rollback));
    let equality = image_reopen_deadline(ReopenAttempt::UpdateTarget, 7_999, true, Some(7));
    assert(equality.is_none()); // checks image_reopen_deadline_rule with image_update_reopen_client::check_image_reopen_deadline_rule in image_update_reopen::managed_material_must_cover_the_exact_reopen_leg
    let after = image_reopen_deadline(ReopenAttempt::UpdateTarget, 7_999, true, Some(8));
    let revive = image_reopen_deadline(ReopenAttempt::Revive, operation, false, None);
    let missing_expiry = image_reopen_deadline(ReopenAttempt::UpdateTarget, 7_999, true, None);
    assert(after == Some(7_999));
    assert(revive.is_none());
    assert(missing_expiry.is_none());
}

pub fn check_image_reopen_live_custody_rule(
    earlier: &ActiveOpLease, observed: Option<ActiveOpLease>, clock: i64,
) {
    let custody = image_reopen_live_custody(earlier, observed, clock);
    assert(match observed { Some(lease) => clock >= lease_facts(&lease).5 ==> custody.is_none(), None => custody.is_none() }); // checks image_reopen_live_custody_rule with image_update_reopen_client::check_image_reopen_live_custody_rule in image_update_reopen::only_the_same_live_or_renewed_lease_can_reopen
    let ghost old = lease_facts(earlier);
    assert(match custody {
        Some(lease) => {
            let new = lease_facts(&lease);
            observed == Some(lease)
                && (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
                    == (old.0, old.1, old.2, old.3, old.4, old.6, old.7)
                && new.5 >= old.5
        },
        None => true,
    });
    let absent = image_reopen_live_custody(earlier, None, clock);
    assert(absent.is_none());
}

pub fn check_image_update_boot_ready_rule(previous: Option<&str>, boot: &str, installed: bool, pending: bool) {
    let ready = image_update_boot_ready(previous, boot, installed, pending);
    assert(ready ==> (previous is None || previous->Some_0@ != boot@)); // checks image_update_boot_ready_rule with image_update_reopen_client::check_image_update_boot_ready_rule in image_update_reopen::receiver_requires_installed_restored_and_distinct_boot
    assert(ready ==> installed && !pending);
    let original = image_update_boot_ready(Some(boot), boot, true, false);
    let absent = image_update_boot_ready(None, boot, true, false);
    let restore = image_update_boot_ready(None, boot, true, true);
    assert(!original && absent && !restore);
}

} // verus!
