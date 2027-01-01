//! Read back which credential an operation has issued, in the transaction that ends it.

use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::{outbox_debt::PreparedMintIdentity, OpExecPhase};
use layer2_core::{
    sandbox::{Sandbox, SandboxCredentialAuthority, SandboxCredentialSource},
    SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;

use super::{
    admission::{has_never_issued, ISSUANCE_COUNTER},
    admission_rules::IssuingOperation,
    issued_rules::{
        create_reads_mint, created_mint, opened_mint_published, revived_mint, rollback_reads_mint,
        sealed_mint_named, OpenedMint, RevivedMint, RolledBackRevive, SealedMint, StoredMint,
    },
    record::{decode, unavailable},
    CredentialIssuance,
};
use crate::{
    retained_provider_readback::ReviveCredentialRenewal,
    retired_credentials::identity::{credential_id, ProviderKeyCheck},
    sandbox_transactions::{conflict, corrupt, ApplyError},
    work_schema::numbered_phase::operation_phase_filter,
};

/// What a rolled back Revive has to revoke.
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveIssuanceDisposition {
    NoDispatch,
    Accepted {
        provider_identity: String,
        provider_key_id: String,
    },
    Unknown {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
}

/// A stored credential as its sealed row names it.
#[derive(Debug, Clone, Copy)]
pub struct SealedCredential<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub generation: i64,
    pub source: &'a SandboxCredentialSource,
    pub key: &'a str,
}

/// A stored credential after its secret was opened.
#[derive(Debug, Clone, Copy)]
pub struct OpenedCredential<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub source: &'a SandboxCredentialSource,
    pub authority: &'a SandboxCredentialAuthority,
    /// Whether its route is the one of the connection that the Sandbox selected.
    pub fits_connection: bool,
}

/// The sealed credentials as their owner reads them.
pub trait CredentialVault: Sync {
    type Sealed: DeserializeOwned + Send + Sync;
    type Opened: Send;

    fn sealed(row: &Self::Sealed) -> SealedCredential<'_>;

    /// Open a credential. A row that cannot be opened is damaged.
    fn open(&self, row: Self::Sealed) -> Result<Self::Opened, String>;

    fn opened<'c>(credential: &'c Self::Opened, sandbox: &Sandbox) -> OpenedCredential<'c>;
}

/// The rows of issued credentials.
pub struct IssuedCredentials<'a, V: CredentialVault> {
    pub sandboxes: &'a Collection<Document>,
    pub intents: &'a Collection<Document>,
    pub credentials: &'a Collection<V::Sealed>,
    pub vault: &'a V,
    pub valid_key: ProviderKeyCheck,
}

impl<V: CredentialVault> IssuedCredentials<'_, V> {
    /// Read what a rolled back Revive has issued, while it still holds its Sandbox.
    // formal: core — Read the held Sandbox, then the issuance, then the key only if the issuance is accepted. | MongoDB driver | Without an issuance the counter of the same Sandbox row must show that none was ever reserved. | credential_issuance::issued_rules::revived_mint
    pub async fn of_revive(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        generation: u64,
    ) -> Result<ReviveIssuanceDisposition, ApplyError> {
        if !rollback_reads_mint(RolledBackRevive {
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            same_sandbox: ctx.sandbox_id == sandbox.id,
            generations: (generation, sandbox.credential.next_generation()),
            managed: sandbox.credential.source.is_managed(),
        }) {
            return Err(conflict());
        }
        let parent = self
            .sandboxes
            .find_one(held_by_rollback(sandbox, ctx, generation)?)
            .projection(doc! { ISSUANCE_COUNTER: 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let Some(intent) = self.issuance(sandbox, session).await? else {
            if has_never_issued(&parent) {
                return Ok(ReviveIssuanceDisposition::NoDispatch);
            }
            return Err(conflict());
        };
        let operation = ctx.keys().credential_issuance_key();
        let fence = ctx.lease.originating_fence();
        match revived_mint(stored_mint(
            sandbox,
            &intent,
            generation,
            operation.as_str(),
            fence,
        )) {
            RevivedMint::Conflict => Err(conflict()),
            RevivedMint::NoDispatch => Ok(ReviveIssuanceDisposition::NoDispatch),
            RevivedMint::Unknown {
                provider_identity,
                request_digest,
            } => Ok(ReviveIssuanceDisposition::Unknown {
                mint_op_id: intent.operation_id.clone(),
                provider_identity: provider_identity.clone(),
                request_digest: request_digest.clone(),
            }),
            RevivedMint::Accepted { provider_identity } => {
                let row = self.credential(sandbox, generation, session).await?;
                let credential = V::sealed(&row);
                if !sealed_mint_matches(sandbox, generation, &credential, self.valid_key) {
                    return Err(conflict());
                }
                Ok(ReviveIssuanceDisposition::Accepted {
                    provider_identity: provider_identity.clone(),
                    provider_key_id: credential.key.to_owned(),
                })
            }
        }
    }

    /// Read the request of the accepted credential that a Create publishes. The caller holds the
    /// Sandbox and ends the transaction.
    // formal: core — Read the accepted issuance, then open and compare its credential. | MongoDB driver and cipher | A row that cannot be opened is reported as damaged. | credential_issuance::issued_rules::created_mint
    pub async fn of_create(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        authority: &SandboxCredentialAuthority,
    ) -> Result<PreparedMintIdentity, ApplyError> {
        let operation = IssuingOperation::Create {
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            same_sandbox: ctx.sandbox_id == sandbox.id,
            pending: false,
        };
        let managed = sandbox.credential.source.is_managed();
        if !create_reads_mint(operation, authority.generation, managed) {
            return Err(conflict());
        }
        let intent = self
            .issuance(sandbox, session)
            .await?
            .ok_or_else(conflict)?;
        let operation = ctx.keys().credential_issuance_key();
        let fence = ctx.lease.originating_fence();
        let (provider_identity, request_digest) = created_mint(stored_mint(
            sandbox,
            &intent,
            authority.generation,
            operation.as_str(),
            fence,
        ))
        .ok_or_else(conflict)?;
        let row = self
            .credential(sandbox, authority.generation, session)
            .await?;
        let credential = self.vault.open(row).map_err(corrupt)?;
        if !opened_mint_matches(sandbox, authority, &V::opened(&credential, sandbox)) {
            return Err(conflict());
        }
        Ok(PreparedMintIdentity {
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        })
    }

    // formal: no decision — Read and check the one issuance of a Sandbox.
    async fn issuance(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Option<CredentialIssuance>, ApplyError> {
        self.intents
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .map(decode)
            .transpose()
            .map_err(corrupt)
    }

    // formal: no decision — Read the stored credential of one generation. Without it the issuance is no proof.
    async fn credential(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        session: &mut ClientSession,
    ) -> Result<V::Sealed, ApplyError> {
        self.credentials
            .find_one(doc! { "_id": credential_id(&sandbox.id, generation) })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)
    }
}

/// Select the Sandbox only while this rollback holds it with the credential that it renewed.
// formal: blocked — Bind the phase of the rollback and its committed renewal. | BSON and MongoDB clock | MongoDB compares the stored row; the test fixes the sent filter. | issued_credentials::a_rollback_reads_only_the_sandbox_that_it_holds
fn held_by_rollback(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    generation: u64,
) -> Result<Document, ApplyError> {
    let renewal = ReviveCredentialRenewal::custody_condition(sandbox, generation)
        .map_err(|error| corrupt(unavailable(error)))?;
    let phase = operation_phase_filter("reviving", ctx, OpExecPhase::FencingRollback, true)
        .map_err(ApplyError::Domain)?;
    Ok(doc! { "$and": [phase, renewal] })
}

// formal: no decision — Put the issuance beside the identity that the operation derives.
fn stored_mint<'a>(
    sandbox: &'a Sandbox,
    intent: &'a CredentialIssuance,
    generation: u64,
    operation: &'a str,
    fence: u64,
) -> StoredMint<'a> {
    StoredMint {
        sandboxes: (intent.sandbox_id.as_str(), sandbox.id.as_str()),
        owners: (intent.owner.as_str(), sandbox.owner.as_str()),
        generations: (intent.generation, generation),
        operations: (&intent.operation_id, operation),
        fences: (intent.original_fence, fence),
        identity: &intent.identity,
        state: intent.state,
    }
}

/// Whether this key was stored for the renewed credential of the Sandbox.
// formal: core — Compare each field of the sealed row with the Sandbox. | Layer 2 Sandbox and key format | The owner of the keys checks their format. | credential_issuance::issued_rules::sealed_mint_named
pub fn sealed_mint_matches(
    sandbox: &Sandbox,
    generation: u64,
    credential: &SealedCredential<'_>,
    valid_key: ProviderKeyCheck,
) -> bool {
    sealed_mint_named(SealedMint {
        sandboxes: (credential.sandbox, sandbox.id.as_str()),
        owners: (credential.owner, sandbox.owner.as_str()),
        generations: (credential.generation, generation),
        same_source: *credential.source == sandbox.credential.source,
        key_valid: valid_key(credential.key),
    })
}

/// Whether the opened credential is the one that the Create publishes.
// formal: core — Compare each field of the opened credential with the Sandbox and the published key. | Layer 2 Sandbox | The source and the key are compared as library values. | credential_issuance::issued_rules::opened_mint_published
pub fn opened_mint_matches(
    sandbox: &Sandbox,
    authority: &SandboxCredentialAuthority,
    credential: &OpenedCredential<'_>,
) -> bool {
    opened_mint_published(OpenedMint {
        sandboxes: (credential.sandbox.as_str(), sandbox.id.as_str()),
        owners: (credential.owner.as_str(), sandbox.owner.as_str()),
        same_source: *credential.source == sandbox.credential.source,
        same_authority: credential.authority == authority,
        fits_connection: credential.fits_connection,
    })
}
