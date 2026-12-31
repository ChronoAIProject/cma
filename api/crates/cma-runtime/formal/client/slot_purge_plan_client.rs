use cma_runtime::slot_purge_plan::*;

use cma_runtime::enforcement::same_bytes;
use vstd::prelude::*;

verus! {

pub fn check_binding() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"bb"); reveal_byteslit(b"w"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(same_bytes(b"w"@, b"w"@));
    assert(b"a"@.len() != b"bb"@.len());
    assert(!same_bytes(b"a"@, b"bb"@));
    assert(!same_bytes(b"bb"@, b"a"@));
    let old = PurgeWorktree { workspace: b"w", name: b"a" };
    let new = PurgeWorktree { workspace: b"w", name: b"bb" };
    let evidence = PurgeRetained { fence: 7, operation: "old", detail: 9u64 };
    let allowed = purge_binding(old, Some(new), Some(evidence), 8);
    let old = PurgeWorktree { workspace: b"w", name: b"a" };
    let new = PurgeWorktree { workspace: b"w", name: b"bb" };
    let evidence = PurgeRetained { fence: 7, operation: "old", detail: 9u64 };
    let stale = purge_binding(old, Some(new), Some(evidence), 7);
    let old = PurgeWorktree { workspace: b"w", name: b"a" };
    let evidence = PurgeRetained { fence: 7, operation: "old", detail: 9u64 };
    let retained = purge_binding(old, None, Some(evidence), 8);
    assert(allowed == PurgeBinding::TreatAsUnbound && stale == PurgeBinding::Refuse && (retained matches PurgeBinding::CheckoutRetained(operation, detail) && operation@ == "old"@ && detail == 9)); // checks purge_binding_rule as slotpurge-binding with slot_purge_plan_client::check_binding in slot_purge_plan::purge_binding_contract
}

pub fn check_inspection() {
    let unbound = purge_inspection(&None::<u64>, Some(9u64));
    let bound = purge_inspection(&Some(7u64), Some(9u64));
    assert(unbound == Some(9u64) && bound.is_none()); // checks purge_inspection_rule as slotpurge-inspection with slot_purge_plan_client::check_inspection in slot_purge_plan::purge_inspection_contract
}

pub fn check_present() {
    let present = purge_check_present(Some(7u64), 9u64);
    let absent = purge_check_present(None::<u64>, 9u64);
    assert(present == Some(9u64) && absent.is_none()); // checks purge_check_present_rule as slotpurge-present with slot_purge_plan_client::check_present in slot_purge_plan::purge_check_present_contract
}

pub fn check_absence() {
    let absent = purge_absence_result::<u64>(Ok(true));
    let present = purge_absence_result::<u64>(Ok(false));
    let refused = purge_absence_result(Err(9u64));
    assert(absent == PurgeAbsence::Continue && present == PurgeAbsence::Refuse && refused == PurgeAbsence::Fenced(9u64)); // checks purge_absence_result_rule as slotpurge-absence with slot_purge_plan_client::check_absence in slot_purge_plan::purge_absence_result_contract
}

pub fn check_preflight() {
    let plan = purge_preflight(&7u64, &9u64);
    assert((plan@[0] matches PurgePreflight::CheckPublication(permit) && *permit == 7) && (plan@[1] matches PurgePreflight::StopWriter(permit, slot) && *permit == 7 && *slot == 9)); // checks purge_preflight_rule as slotpurge-preflight with slot_purge_plan_client::check_preflight in slot_purge_plan::purge_preflight_contract
}

pub fn check_conflict() {
    let pending = purge_conflict_binding(Some((7u64, true)));
    let settled = purge_conflict_binding(Some((7u64, false)));
    assert(pending == Some(7u64) && settled.is_none()); // checks purge_conflict_binding_rule as slotpurge-conflict with slot_purge_plan_client::check_conflict in slot_purge_plan::purge_conflict_binding_contract
}

pub fn check_artifact() {
    let bound = purge_artifact(Some(7u64), 9u64, 11u64);
    let absent = purge_artifact(None::<u64>, 9u64, 11u64);
    assert(bound == PurgeArtifact::Trash(7u64, 9u64) && absent == PurgeArtifact::InspectHome(11u64)); // checks purge_artifact_rule as slotpurge-artifact with slot_purge_plan_client::check_artifact in slot_purge_plan::purge_artifact_contract
}

pub fn check_home() {
    let absent = purge_unbound_home(None::<u64>);
    let occupied = purge_unbound_home(Some(7u64));
    assert(absent && !occupied); // checks purge_unbound_home_rule as slotpurge-home with slot_purge_plan_client::check_home in slot_purge_plan::purge_unbound_home_contract
}

pub fn check_receipt() {
    let receipt = purge_receipt(7u64, 9u64);
    assert(receipt.operation == 7 && receipt.slot == 9 && receipt.live_processes == 0); // checks purge_receipt_rule as slotpurge-receipt with slot_purge_plan_client::check_receipt in slot_purge_plan::purge_receipt_contract
}

pub fn check_pending() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"bb"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(b"a"@.len() != b"bb"@.len());
    assert(!same_bytes(b"a"@, b"bb"@));
    assert(!same_bytes(b"bb"@, b"a"@));
    let matching = purge_pending_conflict(true, Some(b"a"), b"a");
    let foreign = purge_pending_conflict(true, Some(b"bb"), b"a");
    let completed = purge_pending_conflict(false, None, b"a");
    assert(matching && !foreign && !completed); // checks purge_pending_conflict_rule as slotpurge-pending with slot_purge_plan_client::check_pending in slot_purge_plan::purge_pending_conflict_contract
}

pub fn check_read() {
    let retained = purge_read_pending::<u64, u64>(Ok(Some(7)));
    let unreadable = purge_read_pending::<u64, u64>(Err(9));
    assert(retained == Some(7u64) && unreadable.is_none()); // checks purge_read_pending_rule as slotpurge-read with slot_purge_plan_client::check_read in slot_purge_plan::purge_read_pending_contract
}

pub fn check_entry() {
    let dir = purge_pending_directory(true, 7u64);
    let other = purge_pending_directory(false, 9u64);
    assert(dir == Some(7u64) && other.is_none()); // checks purge_pending_directory_rule as slotpurge-entry with slot_purge_plan_client::check_entry in slot_purge_plan::purge_pending_directory_contract
}

pub fn check_adoption() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"bb"); }
    assert(same_bytes(b"a"@, b"a"@));
    assert(same_bytes(b"b"@, b"b"@));
    assert(b"a"@.len() != b"bb"@.len());
    assert(!same_bytes(b"a"@, b"bb"@));
    assert(!same_bytes(b"bb"@, b"a"@));
    let pending = purge_checkout_adoption(Some((b"a", false)), b"a");
    let populated = purge_checkout_adoption(Some((b"a", true)), b"a");
    let foreign = purge_checkout_adoption(Some((b"bb", false)), b"a");
    let missing = purge_checkout_adoption(None, b"a");
    assert(pending && !populated && !foreign && missing); // checks purge_checkout_adoption_rule as slotpurge-adoption with slot_purge_plan_client::check_adoption in slot_purge_plan::purge_checkout_adoption_contract
}

pub fn check_checkout_home() {
    let missing = purge_checkout_home(&None::<u64>);
    let retained = purge_checkout_home(&Some(7u64));
    assert(missing && !retained); // checks purge_checkout_home_rule as slotpurge-checkout-home with slot_purge_plan_client::check_checkout_home in slot_purge_plan::purge_checkout_home_contract
}

pub fn check_checkout_retained() {
    let recorded = purge_checkout_retained::<u64, u64>(Ok(()), 7);
    let fenced = purge_checkout_retained(Err(9u64), 7u64);
    assert(recorded == Ok(7u64) && fenced == Err(9u64)); // checks purge_checkout_retained_rule as slotpurge-checkout-retained with slot_purge_plan_client::check_checkout_retained in slot_purge_plan::purge_checkout_retained_contract
}

pub fn check_checkout_identity() {
    proof { reveal_byteslit(b"a"); reveal_byteslit(b"bb"); reveal_byteslit(b"w"); }
    let current = CheckoutIdentity { operation: b"a", workspace: b"w", worktree: PurgeWorktree { workspace: b"w", name: b"bb" } };
    let expected = CheckoutIdentity { operation: b"a", workspace: b"w", worktree: PurgeWorktree { workspace: b"w", name: b"bb" } };
    let kind = CheckoutUse { registered: false, adoption: None, conversation: false, writer: false };
    let accepted = purge_checkout_identity(current, expected, kind);
    let current = CheckoutIdentity { operation: b"a", workspace: b"w", worktree: PurgeWorktree { workspace: b"w", name: b"bb" } };
    let expected = CheckoutIdentity { operation: b"a", workspace: b"w", worktree: PurgeWorktree { workspace: b"w", name: b"bb" } };
    let kind = CheckoutUse { registered: false, adoption: None, conversation: false, writer: true };
    let refused = purge_checkout_identity(current, expected, kind);
    assert(accepted && !refused); // checks purge_checkout_identity_rule as slotpurge-checkout-identity with slot_purge_plan_client::check_checkout_identity in slot_purge_plan::purge_checkout_identity_contract
}

}
