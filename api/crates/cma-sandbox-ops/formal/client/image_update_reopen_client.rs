use cma_operation_runner::receiver::{
    receiver_quiescence_frame, receiver_resource_frame, ReceiverClaim,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_ops::credential_material::CredentialCustodyError;
use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::{ImageUpdateLeg, ImageUpdateRefusal},
    image_update_reopen::{image_reopen_authority, image_reopen_conversation, image_reopen_custody_material, image_reopen_deadline, image_reopen_live_custody, image_reopen_publication_allowed, image_reopen_publication_claim_matches, image_reopen_publication_lease_matches, image_reopen_publication_millis, image_reopen_target_succeeded, image_update_boot_ready},
    reopen_rules::ReopenAttempt,
};
use vstd::prelude::*;

verus! {

pub fn check_image_reopen_publication_millis_rule(now: i64) {
    let observed = image_reopen_publication_millis(now);
    assert(observed.is_some() <==> now >= 0); // checks image_reopen_publication_millis_rule with image_update_reopen_client::check_image_reopen_publication_millis_rule in native_image_reopen::image_publication_preserves_clock_and_leg
    assert(observed matches Some(value) ==> value as int == now as int);
    let epoch = image_reopen_publication_millis(0);
    assert(epoch == Some(0));
    let before = image_reopen_publication_millis(-1);
    assert(before is None);
}

pub fn check_image_reopen_target_succeeded_rule(rollback: Option<u64>) {
    let target = image_reopen_target_succeeded(&rollback);
    assert(target <==> rollback is None); // checks image_reopen_target_succeeded_rule with image_update_reopen_client::check_image_reopen_target_succeeded_rule in native_image_reopen::image_publication_preserves_clock_and_leg
    let anchor = image_reopen_target_succeeded(&Some(71u64));
    assert(!anchor);
    let target = image_reopen_target_succeeded::<u64>(&None);
    assert(target);
}

pub fn check_image_reopen_conversation_rule(conversation: &str) {
    let stored = image_reopen_conversation(Some(conversation));
    assert(stored == Ok(conversation)); // checks image_reopen_conversation_rule with image_update_reopen_client::check_image_reopen_conversation_rule in native_image_reopen::image_publication_preserves_clock_and_leg
    let missing = image_reopen_conversation(None);
    assert(missing == Err(ImageUpdateRefusal::Fatal));
}

pub fn check_image_reopen_publication_claim_rule(admitted: ReceiverClaim<'_>, observed: ReceiverClaim<'_>) {
    let result = image_reopen_publication_claim_matches(admitted, observed);
    let ghost before = lease_facts(admitted.lease);
    let ghost after = lease_facts(observed.lease);
    let ghost same_lease = (before.0, before.1, before.2, before.3, before.4, before.6, before.7)
        == (after.0, after.1, after.2, after.3, after.4, after.6, after.7);
    let ghost same_receiver = admitted.sandbox@ == observed.sandbox@
        && admitted.generation == observed.generation
        && admitted.attempt == observed.attempt
        && receiver_resource_frame(admitted.resource) == receiver_resource_frame(observed.resource)
        && receiver_quiescence_frame(admitted.target) == receiver_quiescence_frame(observed.target);
    assert(result <==> same_lease && same_receiver); // checks image_reopen_publication_claim_rule with image_update_reopen_client::check_image_reopen_publication_claim_rule in image_update_reopen::publication_claim_preserves_exact_scope_and_lease
    let changed = ReceiverClaim { attempt: 0, ..admitted };
    let different_attempt = ReceiverClaim { attempt: 1, ..admitted };
    let refused = image_reopen_publication_claim_matches(changed, different_attempt);
    assert(!refused);
    let original = image_reopen_publication_claim_matches(admitted, admitted);
    assert(original);
}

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

pub fn check_image_reopen_custody_material_rule(
    observed: Result<Option<u64>, CredentialCustodyError>,
    detail: String,
    corrupt_detail: String,
) {
    let result = image_reopen_custody_material(observed);
    assert(observed == Ok(Some(17u64)) ==> result == Ok(17u64)); // checks image_reopen_custody_material_rule with image_update_reopen_client::check_image_reopen_custody_material_rule in image_update_reopen::image_custody_preserves_material_and_only_retries_unavailability
    assert(result is Ok ==> observed == Ok(Some(result->Ok_0)));
    let accepted = image_reopen_custody_material(Ok(Some(29u64)));
    assert(accepted == Ok(29u64));
    let unavailable = image_reopen_custody_material::<u64>(
        Err(CredentialCustodyError::Unavailable(detail)),
    );
    assert(unavailable == Err(ImageUpdateRefusal::RetryAfterSeconds(1)));
    let corrupt = image_reopen_custody_material::<u64>(
        Err(CredentialCustodyError::Corrupt(corrupt_detail)),
    );
    assert(corrupt == Err(ImageUpdateRefusal::Fatal));
    let duplicate = image_reopen_custody_material::<u64>(Err(CredentialCustodyError::Duplicate));
    let missing = image_reopen_custody_material::<u64>(Ok(None));
    assert(duplicate == Err(ImageUpdateRefusal::Fatal) && missing == Err(ImageUpdateRefusal::Fatal));
}

pub fn check_image_reopen_publication_lease_rule(admitted: &ActiveOpLease, observed: &ActiveOpLease) {
    let result = image_reopen_publication_lease_matches(admitted, observed);
    let ghost a = lease_facts(admitted);
    let ghost b = lease_facts(observed);
    let ghost same = (a.0, a.1, a.2, a.3, a.4, a.6, a.7) == (b.0, b.1, b.2, b.3, b.4, b.6, b.7);
    assert(same ==> result); // checks image_reopen_publication_lease_rule with image_update_reopen_client::check_image_reopen_publication_lease_rule in image_update_reopen::publication_lease_keeps_the_raw_identity_across_either_expiry
    assert(result ==> a.3 == b.3 && a.4 == b.4 && a.6 == b.6);
    assert(a.2 != b.2 || a.7 != b.7 ==> !result);
    let unchanged = image_reopen_publication_lease_matches(admitted, admitted);
    assert(unchanged);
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
