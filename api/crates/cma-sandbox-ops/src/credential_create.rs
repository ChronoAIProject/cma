//! Scope and generation of a credential issued during Sandbox creation.

use std::future::Future;

use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::Sandbox;

use crate::credential_material::{
    credential_source_identity, CredentialError, CredentialMaterial,
};
use crate::credential_material_rules::{issuance_operation_allowed, CredentialIssuanceOperation};

pub mod rules;

use rules::{credential_create_route, CreateCredentialRoute};

// formal: core — Validate the original create context, then execute exactly the selected credential route | credential_create::rules::credential_create_route
pub async fn issue_for_create<Read, ReadResult, Mint, MintResult>(
    sandbox: &Sandbox,
    operation: &OperationContext,
    read: Read,
    mint: Mint,
) -> Result<CredentialMaterial, CredentialError>
where
    Read: FnOnce(u64) -> ReadResult,
    ReadResult: Future<Output = Result<Option<CredentialMaterial>, CredentialError>>,
    Mint: FnOnce(u64) -> MintResult,
    MintResult: Future<Output = Result<CredentialMaterial, CredentialError>>,
{
    if !issuance_operation_allowed(
        operation.sandbox_id.as_str(),
        sandbox.id.as_str(),
        CredentialIssuanceOperation::Create,
        operation.lease.op_kind,
        operation.lease.phase,
    ) || sandbox.validate().is_err()
    {
        return Err(CredentialError::Security(
            "credential issuance does not match the admitted create".into(),
        ));
    }
    let credential = &sandbox.credential;
    match credential_create_route(
        credential_source_identity(&credential.source),
        credential.pending.as_ref().map(|pending| pending.generation),
        credential.key_generation,
    ) {
        CreateCredentialRoute::Read(generation) => read(generation)
            .await?
            .ok_or(CredentialError::Uncertain)?
            .into_owned_by(sandbox),
        CreateCredentialRoute::Mint(generation) => mint(generation).await,
        CreateCredentialRoute::Refuse => Err(CredentialError::Uncertain),
    }
}
