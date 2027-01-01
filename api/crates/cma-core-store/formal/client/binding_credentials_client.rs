use cma_core_store::binding_credentials::rules::*;
use vstd::prelude::*;

verus! {

fn check_binding_custody(name: &str, other: &str)
    requires other@ != name@,
{
    let own = binding_custody_admitted((name, name), false);
    let foreign = binding_custody_admitted((name, other), false);
    let managed = binding_custody_admitted((name, name), true);
    assert(own && !foreign && !managed); // checks binding_custody_rule with check_binding_custody in binding_credentials::a_binding_reaches_supplied_credentials_of_its_database
}

fn check_used_credential(name: &str, other: &str)
    requires other@ != name@,
{
    let credential = UsedCredential { sandboxes: (name, name), owners: (name, name), same_source: true, same_authority: true };
    let own = credential_used(credential);
    let sandbox = credential_used(UsedCredential { sandboxes: (other, name), ..credential });
    let owner = credential_used(UsedCredential { owners: (other, name), ..credential });
    let source = credential_used(UsedCredential { same_source: false, ..credential });
    let authority = credential_used(UsedCredential { same_authority: false, ..credential });
    assert(own && !sandbox && !owner && !source && !authority); // checks used_credential_rule with check_used_credential in binding_credentials::a_sandbox_uses_exactly_its_recorded_credential
}

fn check_retained_credential(name: &str, other: &str)
    requires other@ != name@,
{
    let credential = RetainedCredential {
        sandboxes: (name, name), owners: (name, name), fingerprints: (name, name), same_source: true, same_secret: true,
    };
    let same = credential_retained(credential);
    let sandbox = credential_retained(RetainedCredential { sandboxes: (other, name), ..credential });
    let owner = credential_retained(RetainedCredential { owners: (other, name), ..credential });
    assert(same && !sandbox && !owner);
    let fingerprint = credential_retained(RetainedCredential { fingerprints: (other, name), ..credential });
    let source = credential_retained(RetainedCredential { same_source: false, ..credential });
    let secret = credential_retained(RetainedCredential { same_secret: false, ..credential });
    assert(!fingerprint && !source && !secret); // checks retained_credential_rule with check_retained_credential in binding_credentials::a_repeated_write_keeps_only_the_same_credential
}

fn check_forgotten_credential(name: &str, other: &str)
    requires other@ != name@,
{
    let own = credential_forgotten((name, name), (name, name), false);
    let sandbox = credential_forgotten((other, name), (name, name), false);
    let owner = credential_forgotten((name, name), (other, name), false);
    let managed = credential_forgotten((name, name), (name, name), true);
    assert(own && !sandbox && !owner && !managed); // checks forgotten_credential_rule with check_forgotten_credential in binding_credentials::a_binding_removes_only_its_own_supplied_credentials
}

fn check_comparable_credential(name: &str, other: &str)
    requires other@ != name@,
{
    let credential = ComparableCredential {
        sandboxes: (name, name), owners: (name, name), generations: (3, 3), fingerprints: (name, name), same_source: true,
    };
    let own = credential_comparable(credential);
    let sandbox = credential_comparable(ComparableCredential { sandboxes: (other, name), ..credential });
    let owner = credential_comparable(ComparableCredential { owners: (other, name), ..credential });
    let generation = credential_comparable(ComparableCredential { generations: (4, 3), ..credential });
    assert(own && !sandbox && !owner && !generation);
    let fingerprint = credential_comparable(ComparableCredential { fingerprints: (other, name), ..credential });
    let source = credential_comparable(ComparableCredential { same_source: false, ..credential });
    assert(own && !fingerprint && !source); // checks comparable_credential_rule with check_comparable_credential in binding_credentials::a_secret_is_compared_only_behind_the_same_row
}

fn check_forgotten_credentials(
    good: ForgottenRow<'_>, bad: ForgottenRow<'_>, all: &[ForgottenRow<'_>], first: &[ForgottenRow<'_>],
    last: &[ForgottenRow<'_>], none: &[ForgottenRow<'_>],
)
    requires
        row_forgotten(good), !row_forgotten(bad),
        all@ == seq![good, good], first@ == seq![bad, good], last@ == seq![good, bad], none@.len() == 0,
{
    let whole = credentials_forgotten(all, true);
    let cut = credentials_forgotten(all, false);
    let early = credentials_forgotten(first, true);
    let late = credentials_forgotten(last, true);
    let empty = credentials_forgotten(none, true);
    assert(!row_forgotten(first@[0]) && !row_forgotten(last@[1]));
    assert(!row_forgotten(ForgottenRow { named: false, ..good }) && !row_forgotten(ForgottenRow { managed: true, ..good }));
    assert(whole && empty && !cut && !early && !late); // checks forgotten_credentials_rule with check_forgotten_credentials in binding_credentials::every_stored_row_decides_about_the_removal
}

}
