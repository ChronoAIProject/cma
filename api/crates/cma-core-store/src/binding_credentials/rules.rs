//! Which stored credential belongs to a binding, and when it may be kept, used or removed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A binding reaches credentials only in its own database, and only credentials that a person supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures binding_custody_rule(databases, managed, admitted)
))]
pub fn binding_custody_admitted(databases: (&str, &str), managed: bool) -> bool {
    databases.0 == databases.1 && !managed
}

/// A stored credential beside the Sandbox that uses it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct UsedCredential<'a> {
    /// Each pair names the credential first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub same_source: bool,
    pub same_authority: bool,
}

// Rule — A Sandbox uses only its own credential with exactly the source and the authority that it recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures used_credential_rule(credential, used)))]
pub fn credential_used(credential: UsedCredential<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.same_source
        && credential.same_authority
}

/// A stored credential beside the one that takes the same place.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RetainedCredential<'a> {
    /// Each pair names the stored credential first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub fingerprints: (&'a str, &'a str),
    pub same_source: bool,
    pub same_secret: bool,
}

// Rule — A repeated write keeps the stored credential only when it is the same one.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures retained_credential_rule(credential, same)))]
pub fn credential_retained(credential: RetainedCredential<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.fingerprints.0 == credential.fingerprints.1
        && credential.same_source
        && credential.same_secret
}

// Rule — A binding removes only credentials of its own Sandbox and owner that a person supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(forgotten =>
    ensures forgotten_credential_rule(sandboxes, owners, managed, forgotten)
))]
pub fn credential_forgotten(sandboxes: (&str, &str), owners: (&str, &str), managed: bool) -> bool {
    sandboxes.0 == sandboxes.1 && owners.0 == owners.1 && !managed
}

/// A stored row beside the credential that takes its place, without their secrets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ComparableCredential<'a> {
    /// Each pair names the stored row first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub fingerprints: (&'a str, &'a str),
    pub same_source: bool,
}

// Rule — A stored secret is opened for a comparison only when everything that stands in clear is the same.
#[cfg_attr(verus_keep_ghost, verus_spec(comparable =>
    ensures comparable_credential_rule(credential, comparable)
))]
pub fn credential_comparable(credential: ComparableCredential<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.generations.0 == credential.generations.1
        && credential.fingerprints.0 == credential.fingerprints.1
        && credential.same_source
}

/// What a removal reads in clear of one stored row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ForgottenRow<'a> {
    /// The row has the known form and stands under its own name.
    pub named: bool,
    /// Each pair names the stored row first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub managed: bool,
}

// Rule — The credentials of a Sandbox are removed only after the complete scan, and only when every one of its rows may go.
#[cfg_attr(verus_keep_ghost, verus_spec(forgotten =>
    ensures forgotten_credentials_rule(rows@, complete, forgotten)
))]
pub fn credentials_forgotten(rows: &[ForgottenRow<'_>], complete: bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] row_forgotten(rows@[i]),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let row = rows[index];
        let fits = row.named && credential_forgotten(row.sandboxes, row.owners, row.managed);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(fits == row_forgotten(rows@[index as int])); }
        if !fits {
            return false;
        }
        index += 1;
    }
    complete
}
