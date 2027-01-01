use layer2_core::sandbox::RetirementAuthorityVersion;

use super::*;

pub(crate) use cma_sandbox_ops::outbox_candidate::CREDENTIAL_ISSUANCE_AUTHORITY;
use cma_sandbox_ops::outbox_records::credential_seal;

// formal: no decision — Forward the authority with the application's check of a mint's name.
pub(in crate::store) fn validate_sealed_credential_authority(
    authority: &SealedCredentialAuthority,
    owner: &SubjectId,
    sandbox: &SandboxId,
    targets: &[CredentialTarget],
) -> Result<(), WriterError> {
    let mint_name = super::ROW_CHECKS.mint_name;
    credential_seal::validate_sealed_credential_authority(
        authority, owner, sandbox, targets, mint_name,
    )
}

// formal: no decision — Forward the row with the application's two checks.
pub(crate) fn decode_sealed_credential_authority(
    row: &Document,
) -> Result<Option<SealedCredentialAuthority>, WriterError> {
    credential_seal::decode_sealed_credential_authority(row, super::ROW_CHECKS)
}

pub(crate) use cma_core_store::outbox_debt_storage::RetireDebtPlanContext as RetireDebtContext;

pub(crate) use cma_core_store::outbox_debt_storage::SealedCredentialIssuance;
pub(crate) use cma_sandbox_ops::outbox_debt_claim::SealedCredentialAuthority;
pub(crate) type SealedCredentialTargetAuthority =
    cma_core_store::outbox_debt_storage::SealedCredentialTargetAuthority<
        RetirementAuthorityVersion,
    >;

impl OutboxDebtStore {
    // formal: no decision — Lend the current session and the original authority builder.
    pub(in crate::store) async fn transfer_mint_guard_for_retirement(
        &self,
        tx: &mut ClientSession,
        original_guard: &GuardRef,
        winning_origin: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<RetireCredentialGroup, WriterError> {
        self.debts(tx)
            .transfer_mint_guard(
                original_guard,
                winning_origin,
                targets,
                now_ms,
                context,
                seal_credential,
            )
            .await
    }

    // formal: no decision — Lend the current session and the original authority builder.
    pub(in crate::store) async fn upsert_pending_with_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        self.debts(tx)
            .upsert_sealed(origin, intents, now_ms, context, seal_credential)
            .await
    }

    // formal: no decision — Lend the current session and the original authority builder.
    pub(in crate::store) async fn seal_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<(), WriterError> {
        self.debts(tx).seal_credential(origin, build).await
    }
}
