use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::credential_material_rules::{CredentialAuthorityIdentity, CredentialSourceIdentity, MaterialOwner};
use cma_sandbox_ops::worker::credential_rules::*;
use cma_types::content_digest::order::{first_difference, lex_less};
use vstd::prelude::*;

verus! {
pub fn check_pending_replacement_rule(
    lease: Option<&u64>,
    source: CredentialSourceIdentity<'_>,
    generation: u64,
    pending: Option<CredentialAuthorityIdentity<'_>>,
    previous_key: Option<&str>,
) {
    let scope = pending_replacement(lease, source, generation, pending, previous_key);
    assert(scope.is_some() ==> lease.is_none() && pending.is_some());
    assert(scope.is_some() ==> scope.unwrap()@ == pending.unwrap().grant_fingerprint@);
    let stored = example_authority();
    let eligible = pending_replacement(None::<&u64>, CredentialSourceIdentity::Managed, 7, Some(stored), Some("old"));
    assert(eligible.is_some() && eligible.unwrap()@ == "grant"@);
    let refused = pending_replacement(None::<&u64>, CredentialSourceIdentity::Managed, 7, Some(stored), Some("new"));
    assert(refused.is_none()); // checks pending_replacement_rule with check_pending_replacement_rule in credential::pending_replacement_rule
    let leased = pending_replacement(Some(&5u64), CredentialSourceIdentity::Managed, 7, Some(stored), None);
    assert(leased.is_none());
    let supplied = pending_replacement(None::<&u64>, CredentialSourceIdentity::Provided { digest: "digest" }, 7, Some(stored), None);
    assert(supplied.is_none());
}

fn example_authority() -> (authority: CredentialAuthorityIdentity<'static>)
    ensures authority.generation == 7, authority.provider_key_id@ == "new"@,
        authority.provider_state_version == 3, authority.issued_at@ == "issued"@,
        authority.expires_at@ == "expiry"@, authority.grant_fingerprint@ == "grant"@
{
    CredentialAuthorityIdentity {
        generation: 7, provider_key_id: "new", provider_state_version: 3,
        issued_at: "issued", expires_at: "expiry", grant_fingerprint: "grant",
    }
}

pub fn check_credential_delivery_rule(
    evidence: CredentialDeliveryEvidence<'_, u64>,
    supplied: CredentialAuthorityIdentity<'_>,
    at: &[u8],
) {
    let ghost expected_runtime = evidence.runtime;
    let ghost pending = evidence.pending;
    let selected = credential_delivery(evidence, supplied, at);
    assert(selected.is_some() ==> selected == expected_runtime && pending.is_some());
    let approved = example_authority();
    let runtime = 23u64;
    let allowed = credential_delivery(CredentialDeliveryEvidence {
        status: SandboxStatus::Active, runtime: Some(&runtime), generation: 7,
        pending: Some(approved), previous_key: Some("old"), updated_at: &[49u8],
    }, approved, &[49u8]);
    assert(allowed.is_some() && *allowed.unwrap() == 23);
    let wrong_version = CredentialAuthorityIdentity { provider_state_version: 2, ..approved };
    let refused = credential_delivery(CredentialDeliveryEvidence {
        status: SandboxStatus::Active, runtime: Some(&runtime), generation: 7,
        pending: Some(approved), previous_key: Some("old"), updated_at: &[49u8],
    }, wrong_version, &[49u8]);
    assert(refused.is_none()); // checks credential_delivery_rule with check_credential_delivery_rule in credential::credential_delivery_rule
    let proposed = &[48u8];
    let retained = &[49u8];
    assert(first_difference(proposed@, retained@, 0));
    assert(lex_less(proposed@, retained@));
    let stale = credential_delivery(CredentialDeliveryEvidence {
        status: SandboxStatus::Active, runtime: Some(&runtime), generation: 7,
        pending: Some(approved), previous_key: Some("old"), updated_at: retained,
    }, approved, proposed);
    assert(stale.is_none());
}
pub fn check_credential_publication_rule(source: CredentialSourceIdentity<'_>, previous: Option<&str>) {
    let publication = credential_publication(source, previous);
    assert(source is Managed || source is ManagedConnection ==> publication is Managed);
    let absent = credential_publication(CredentialSourceIdentity::Binding { id: "id", endpoint: None }, None);
    assert(absent is MissingPrevious); // checks credential_publication_rule with check_credential_publication_rule in credential::credential_delivery_rule
    let old = credential_publication(CredentialSourceIdentity::Provided { digest: "hash" }, Some("before"));
    assert(match old { CredentialPublication::Supplied(key) => key@ == "before"@, _ => false });
}

pub fn check_credential_retains_debt_rule(previous: &str, debt: &str) {
    let retain = credential_retains_debt(previous, debt);
    assert(retain ==> previous@ != debt@);
    let retired = credential_retains_debt("retired", "retired");
    assert(!retired); // checks credential_retains_debt_rule with check_credential_retains_debt_rule in credential::credential_delivery_rule
    let other = credential_retains_debt("retired", "different");
    assert(other);
}
pub fn check_credential_scope_rule(pending: &str, effective: &str) {
    let allowed = credential_scope(pending, effective);
    assert(allowed ==> pending@ == effective@);
    let allowed = credential_scope("current", "current");
    assert(allowed);
    let refused = credential_scope("old", "current");
    assert(!refused); // checks credential_scope_rule with check_credential_scope_rule in credential::credential_scope_rule
}
pub fn check_rotation_generation_rule(generation: u64) {
    let fence = rotation_generation(generation);
    assert(fence.is_some() ==> fence.unwrap() == generation && generation > 0);
    let fence = rotation_generation(7);
    assert(fence == Some(7));
    let refused = rotation_generation(0);
    assert(refused.is_none()); // checks rotation_generation_rule with check_rotation_generation_rule in credential::rotation_generation_rule
}
pub fn check_credential_revision_rule(revision: u64) {
    let next = credential_revision(revision);
    assert(next.is_some() ==> next.unwrap() as int == revision as int + 1);
    let next = credential_revision(7);
    assert(next == Some(8));
    let refused = credential_revision(u64::MAX);
    assert(refused.is_none()); // checks credential_revision_rule with check_credential_revision_rule in credential::credential_revision_rule
}
pub fn check_managed_delivery_valid_rule(now: u64, expiry: u64, margin: u64) {
    let allowed = managed_delivery_valid(now, Some(expiry), margin);
    assert(allowed ==> expiry as int > now as int + margin as int);
    let allowed = managed_delivery_valid(100, Some(401), 300);
    assert(allowed);
    let expired = managed_delivery_valid(100, Some(400), 300);
    assert(!expired); // checks managed_delivery_valid_rule with check_managed_delivery_valid_rule in credential::managed_delivery_valid_rule
}
pub fn check_credential_rotation_due_rule(issued: u64, expiry: u64, age: u64, margin: u64) {
    let due = credential_rotation_due(issued, expiry, age, margin);
    assert(due.is_some() ==> due.unwrap() as int <= issued as int + age as int);
    let expiry_first = credential_rotation_due(100, 410, 400, 300);
    assert(expiry_first == Some(110)); // checks credential_rotation_due_rule with check_credential_rotation_due_rule in credential::credential_rotation_due_rule
    let invalid = credential_rotation_due(100, 299, 400, 300);
    assert(invalid.is_none());
}

pub fn check_credential_rotation_receiver_rule(
    sandbox: &str,
    stored: (Option<u64>, Option<&str>),
    observed: (&str, u64, &str),
) {
    let selected = credential_rotation_receiver(sandbox, stored, observed);
    assert(selected ==> stored.0 == Some(observed.1) && stored.1.is_some());
    let exact = credential_rotation_receiver("sandbox", (Some(8), Some("old-boot")), ("sandbox", 8, "old-boot"));
    assert(exact);
    let wrong_boot = credential_rotation_receiver("sandbox", (Some(8), Some("old-boot")), ("sandbox", 8, "new-boot"));
    assert(!wrong_boot); // checks credential_rotation_receiver_rule with check_credential_rotation_receiver_rule in credential::credential_rotation_receiver_rule
    let unknown = credential_rotation_receiver("sandbox", (None, Some("old-boot")), ("sandbox", 8, "old-boot"));
    assert(!unknown);
}

pub fn check_credential_rotation_receipt_rule(sent: (u64, &str), received: (u64, &str), installed: bool) {
    let accepted = credential_rotation_receipt(sent, received, installed);
    assert(accepted ==> received.0 == sent.0 && received.1@ == sent.1@ && installed);
    let exact = credential_rotation_receipt((8, "operation"), (8, "operation"), true);
    assert(exact);
    let foreign = credential_rotation_receipt((8, "operation"), (8, "another"), true);
    assert(!foreign); // checks credential_rotation_receipt_rule with check_credential_rotation_receipt_rule in credential::credential_rotation_receipt_rule
    let unapplied = credential_rotation_receipt((8, "operation"), (8, "operation"), false);
    assert(!unapplied);
}


pub fn check_displaced_credential_readback_rule() {
    let expected = MaterialOwner {
        sandbox: "sandbox", owner: "alice", source: CredentialSourceIdentity::Managed,
    };
    let retained = example_authority();
    let matched = displaced_credential_readback(Some((expected, retained)), (expected, retained));
    assert(matched);
    let foreign = MaterialOwner {
        sandbox: "sandbox", owner: "bob", source: CredentialSourceIdentity::Managed,
    };
    let wrong_owner = displaced_credential_readback(Some((foreign, retained)), (expected, retained));
    assert(!wrong_owner); // checks displaced_credential_readback_rule with check_displaced_credential_readback_rule in credential::displaced_credential_readback_rule
    let wrong_scope = CredentialAuthorityIdentity { grant_fingerprint: "other-scope", ..retained };
    let wrong = displaced_credential_readback(Some((expected, wrong_scope)), (expected, retained));
    assert(!wrong);
    let missing = displaced_credential_readback(None, (expected, retained));
    assert(!missing);
}

pub fn check_credential_maintenance_rule() {
    let pending = 17u64;
    let debt = 21u64;
    let due = credential_maintenance(CredentialSourceIdentity::Managed, false, Some(&pending), Some(&debt), Some(6), 6);
    assert(match due { CredentialMaintenance::Deliver(selected) => *selected == 17, _ => false });
    let replacement = credential_maintenance(CredentialSourceIdentity::Managed, true, Some(&pending), Some(&debt), Some(6), 6);
    assert(match replacement { CredentialMaintenance::Issue(Some(selected)) => *selected == 17, _ => false });
    let cleanup = credential_maintenance(CredentialSourceIdentity::Managed, false, None::<&u64>, Some(&debt), Some(6), 6);
    assert(cleanup is Clean); // checks credential_maintenance_rule with check_credential_maintenance_rule in credential::credential_maintenance_rule
    let newer_scope = credential_maintenance(CredentialSourceIdentity::Managed, false, None::<&u64>, None::<&u64>, Some(6), 6);
    assert(matches!(newer_scope, CredentialMaintenance::Issue(None)));
    let same_scope = credential_maintenance(CredentialSourceIdentity::Managed, false, None::<&u64>, None::<&u64>, Some(6), 5);
    assert(same_scope is CheckRotation);
    let supplied = credential_maintenance(CredentialSourceIdentity::Provided { digest: "hash" }, false, None::<&u64>, Some(&debt), None, 6);
    assert(supplied is Idle);
}

pub fn check_credential_rotation_clock_rule() {
    let boundary = credential_rotation_clock(Some((10, 88)), Some((10, 88)));
    assert(boundary); // checks credential_rotation_clock_rule with check_credential_rotation_clock_rule in credential::credential_rotation_clock_rule
    let early = credential_rotation_clock(Some((10, 88)), Some((10, 87)));
    assert(!early);
    let next = credential_rotation_clock(Some((10, 999_999_999)), Some((11, 0)));
    assert(next);
    let no_due = credential_rotation_clock(None, Some((11, 0)));
    assert(!no_due);
}

}
