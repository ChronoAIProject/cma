verus! {

pub open spec fn binding_custody_rule(databases: (&str, &str), managed: bool, admitted: bool) -> bool {
    admitted == (databases.0@ == databases.1@ && !managed)
}

pub open spec fn used_credential_rule(credential: UsedCredential<'_>, used: bool) -> bool {
    used == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.same_source && credential.same_authority)
}

pub open spec fn retained_credential_rule(credential: RetainedCredential<'_>, same: bool) -> bool {
    same == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.fingerprints.0@ == credential.fingerprints.1@
        && credential.same_source && credential.same_secret)
}

pub open spec fn forgotten_credential_rule(
    sandboxes: (&str, &str), owners: (&str, &str), managed: bool, forgotten: bool,
) -> bool {
    forgotten == (sandboxes.0@ == sandboxes.1@ && owners.0@ == owners.1@ && !managed)
}

pub open spec fn comparable_credential_rule(credential: ComparableCredential<'_>, comparable: bool) -> bool {
    comparable == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.generations.0 == credential.generations.1
        && credential.fingerprints.0@ == credential.fingerprints.1@
        && credential.same_source)
}

pub open spec fn row_forgotten(row: ForgottenRow<'_>) -> bool {
    row.named && forgotten_credential_rule(row.sandboxes, row.owners, row.managed, true)
}

pub open spec fn forgotten_credentials_rule(rows: Seq<ForgottenRow<'_>>, complete: bool, forgotten: bool) -> bool {
    forgotten == (complete
        && forall |i: int| 0 <= i < rows.len() ==> #[trigger] row_forgotten(rows[i]))
}

}
