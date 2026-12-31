//! Parent custody retained by every save while a native retirement action is admitted.

use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, SandboxCredentialState};
use mongodb::bson::Document;

pub mod rules;
use rules::{credential_custody, parent_custody, settled_credential, CredentialCustody};

// formal: core — Decode the action of the stored row, then require its custody on both parents. | sandbox_storage::retirement_parent_custody::rules::parent_custody
pub fn preserve_custody<A>(
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    action_from: impl FnOnce(&Document) -> Result<Option<A>, SandboxStoreError>,
    matches: impl Fn(&A, &Sandbox) -> bool,
) -> Result<(), SandboxStoreError> {
    let action = action_from(row)?;
    parent_custody(
        action.as_ref(),
        current,
        next,
        matches,
        |current: &Sandbox, next: &Sandbox| current.lifecycle == next.lifecycle,
        |current: &Sandbox, next: &Sandbox| {
            preserves_credential_custody(&current.credential, &next.credential)
        },
    )
    .map_err(|_| SandboxStoreError::Conflict)
}

// formal: core — Accept the unchanged credential or exactly its settled form. | sandbox_storage::retirement_parent_custody::rules::credential_custody
fn preserves_credential_custody(
    current: &SandboxCredentialState,
    next: &SandboxCredentialState,
) -> bool {
    credential_custody(
        current,
        next,
        settled,
        |left: &SandboxCredentialState, right: &SandboxCredentialState| left == right,
    )
}

// formal: core — Healthy recovery can settle ordinary revocations while dispatch custody stays on the original runtime. It cannot publish new key authority. | sandbox_storage::retirement_parent_custody::rules::settled_credential
fn settled(credential: &SandboxCredentialState) -> SandboxCredentialState {
    let SandboxCredentialState {
        source,
        reaches,
        service_grants,
        service_scope,
        key_generation,
        delivered,
        current,
        pending,
        revoke_debt,
        sign_in,
    } = credential.clone();
    let CredentialCustody {
        retained: (source, reaches, service_grants, service_scope, key_generation, sign_in),
        delivered,
        current,
        pending,
        revoke_debt,
    } = settled_credential(CredentialCustody {
        retained: (
            source,
            reaches,
            service_grants,
            service_scope,
            key_generation,
            sign_in,
        ),
        delivered,
        current,
        pending,
        revoke_debt,
    });
    SandboxCredentialState {
        source,
        reaches,
        service_grants,
        service_scope,
        key_generation,
        delivered,
        current,
        pending,
        revoke_debt,
        sign_in,
    }
}
