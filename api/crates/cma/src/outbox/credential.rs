//! Settle managed credential debt from the original issuer evidence.

use crate::{
    auth::{keys::KeyIssuer, persistence::SecretValue},
    sandbox::OwnerTokenSource,
    store::outbox_debts::{
        AttemptError, AttemptResult, CredentialTarget, DebtCandidate, LateMintWatchHandoff,
        LateMintWatchTarget, SealedCredentialAuthority,
    },
};
use cma_auth::auth::keys::valid_provider_key_id;
use cma_sandbox_ops::outbox_credential_reauthorization::{
    qualify, QualificationFailure, Qualified, ReauthorizationPort, ReauthorizationReadError,
};
use cma_sandbox_ops::outbox_credential_rules::{
    credential_gate, credential_merge_deferral, credential_receipt, ReauthorizationGate,
    ReceiptDisposition,
};
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};
use layer2_core::{DerivedOpKey, SubjectId};
use sha2::{Digest, Sha256};

mod direct;
#[cfg(test)]
use direct::NoQuiescenceClock;
pub(crate) use direct::QuiescenceSchedule;
#[cfg(test)]
pub(crate) use direct::DIRECT_MINT_QUIESCENCE_MS;
use direct::{
    has_linked_issued_key, is_digest, DirectContext, DirectOutcome, MintQuiescence, QuiescenceClock,
};
pub(in crate::outbox) use direct::{issuer_failure, listing_failure};

pub(crate) use cma_sandbox_ops::outbox_credential_rules::CredentialFailure;
pub(crate) use cma_sandbox_ops::outbox_late_mint_rules::CredentialSettlement;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ExactKeyDisposition {
    Pending,
    // Only fixture issuers return an exact key retirement receipt.
    #[cfg(test)]
    Revoked,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct ExactKeyReceipt {
    pub provider_identity: String,
    pub owner: SubjectId,
    pub key_id: String,
    pub receipt_id: String,
    pub revision: u64,
    pub disposition: ExactKeyDisposition,
}

/// With receipt settlement, the key-only path needs a positive issuer receipt
/// for this exact key. A generic successful HTTP response or a key-list miss is
/// insufficient there.
#[async_trait::async_trait]
pub(crate) trait ExactKeyRetirement: Send + Sync {
    async fn revoke_with_receipt(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        key_id: &str,
        grant: &SecretValue,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<ExactKeyReceipt, CredentialFailure>;
}

pub(crate) struct CredentialRetirement<'a> {
    pub issuer: &'a KeyIssuer,
    pub grants: &'a dyn OwnerTokenSource,
    pub exact_keys: Option<&'a dyn ExactKeyRetirement>,
    pub settlement: CredentialSettlement,
}

impl<'a> From<&'a super::worker::CredentialEffects> for CredentialRetirement<'a> {
    fn from(effects: &'a super::worker::CredentialEffects) -> Self {
        Self {
            issuer: &effects.issuer,
            grants: effects.grants.as_ref(),
            exact_keys: effects.exact_keys.as_deref(),
            settlement: effects.settlement,
        }
    }
}

/// Retire every target of one claimed credential debt. Without automated
/// owner reauthorization recovery, a debt parked for reauthorization is held
/// before any grant or issuer request, and one that newly needs it is held
/// instead of retried, so only an explicit operator resume reopens it.
pub(crate) async fn deliver(
    effects: Option<&super::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, CredentialFailure> {
    deliver_with_schedule(
        effects,
        store,
        row,
        targets,
        current,
        QuiescenceSchedule::default(),
    )
    .await
}

pub(crate) async fn deliver_with_schedule(
    effects: Option<&super::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
    schedule: QuiescenceSchedule,
) -> Result<AttemptResult, CredentialFailure> {
    use CredentialFailure::{Permanent, Retry};

    if targets.is_empty() {
        return Err(Permanent(AttemptError::InvalidPayload));
    }
    let effects = effects.ok_or(Retry(AttemptError::Unavailable))?;
    let hold = AttemptResult::Hold {
        error: AttemptError::ReauthorizationRequired,
    };
    let qualified = match credential_gate(
        row.reauthorization_parked,
        row.reauthorization_admission.is_some(),
        effects.reauthorization_recovery,
    ) {
        ReauthorizationGate::Hold => return Ok(hold),
        ReauthorizationGate::Qualify => {
            let port = DebtReauthorizationPort {
                grants: effects.grants.as_ref(),
                store,
                row,
            };
            match qualify(&port, row.sealed_grant, row.reauthorization_admission).await {
                Ok(Qualified::Readmit(admission)) => {
                    return Ok(AttemptResult::Readmit { admission });
                }
                Ok(Qualified::Send(token)) => Some(token),
                Ok(Qualified::Original) => None,
                Err(QualificationFailure::ReauthorizationRequired) => {
                    return Err(Retry(AttemptError::ReauthorizationRequired));
                }
                Err(QualificationFailure::Unavailable) => {
                    return Err(Retry(AttemptError::Unavailable));
                }
            }
        }
        ReauthorizationGate::Original => None,
    };
    deliver_targets(
        effects,
        DeliverContext {
            owner_id: &row.owner_id,
            mint_quiescence_anchor_ms: row.mint_quiescence_anchor_ms,
            schedule,
            authority: row.credential_issuance_authority.as_ref(),
            targets,
            qualified: qualified.as_ref(),
        },
        |target_digest| row.effect_key("revoke", target_digest),
        current,
        store,
    )
    .await
}

struct DeliverContext<'a> {
    owner_id: &'a SubjectId,
    mint_quiescence_anchor_ms: Option<i64>,
    schedule: QuiescenceSchedule,
    authority: Option<&'a SealedCredentialAuthority>,
    targets: &'a [CredentialTarget],
    qualified: Option<&'a SecretValue>,
}

async fn deliver_targets(
    effects: &super::worker::CredentialEffects,
    context: DeliverContext<'_>,
    effect_key_for: impl Fn(&str) -> Option<DerivedOpKey>,
    current: &(dyn Fn() -> bool + Send + Sync),
    clock: &dyn QuiescenceClock,
) -> Result<AttemptResult, CredentialFailure> {
    use CredentialFailure::Retry;

    let hold = AttemptResult::Hold {
        error: AttemptError::ReauthorizationRequired,
    };
    let retirement = CredentialRetirement::from(effects);
    let mut receipts = Vec::with_capacity(context.targets.len());
    let mut watch_targets = Vec::new();
    let mut deferred: Option<(i64, Option<i64>)> = None;
    let mut attempt_revoked = std::collections::BTreeMap::new();
    for target in context.targets {
        let key = effect_key_for(&digest(target)?);
        let mint_quiescence = match (retirement.settlement, target) {
            (CredentialSettlement::DirectRevocation, CredentialTarget::Mint { .. })
                if !has_linked_issued_key(context.authority, context.targets, target) =>
            {
                Some(MintQuiescence {
                    anchor_ms: context.mint_quiescence_anchor_ms,
                    window_ms: context.schedule.quiescence_ms,
                })
            }
            _ => None,
        };
        match retirement
            .retire_with(
                RetireRequest {
                    owner: context.owner_id,
                    target,
                    effect_key: key.as_ref(),
                    qualified: context.qualified,
                    mint_quiescence,
                },
                &mut attempt_revoked,
                clock,
                current,
            )
            .await
        {
            Ok(RetireOutcome::Receipt { receipt, watch }) => {
                receipts.push(receipt);
                if let Some(target) = watch {
                    watch_targets.push(target);
                }
            }
            Ok(RetireOutcome::Defer {
                next_attempt_at_ms,
                anchor_ms,
            }) => {
                deferred = Some(credential_merge_deferral(
                    deferred,
                    next_attempt_at_ms,
                    anchor_ms,
                ));
            }
            Err(Retry(AttemptError::ReauthorizationRequired))
                if !effects.reauthorization_recovery =>
            {
                return Ok(hold)
            }
            Err(failure) => return Err(failure),
        }
    }
    if let Some((next_attempt_at_ms, anchor_ms)) = deferred {
        return Ok(AttemptResult::DeferMintQuiescence {
            next_attempt_at_ms,
            anchor_ms,
        });
    }
    let evidence_id = digest(&receipts)?;
    if watch_targets.is_empty() {
        Ok(AttemptResult::Settled { evidence_id })
    } else {
        Ok(AttemptResult::SettledWithLateMintWatch {
            evidence_id,
            watch: LateMintWatchHandoff {
                targets: watch_targets,
                initial_delay_ms: context.schedule.watch_initial_delay_ms,
                horizon_ms: context.schedule.watch_horizon_ms,
            },
        })
    }
}

struct RetireRequest<'a> {
    owner: &'a SubjectId,
    target: &'a CredentialTarget,
    effect_key: Option<&'a DerivedOpKey>,
    qualified: Option<&'a SecretValue>,
    mint_quiescence: Option<MintQuiescence>,
}

enum RetireOutcome {
    Receipt {
        receipt: String,
        watch: Option<LateMintWatchTarget>,
    },
    Defer {
        next_attempt_at_ms: i64,
        anchor_ms: Option<i64>,
    },
}

struct DebtReauthorizationPort<'a> {
    grants: &'a dyn OwnerTokenSource,
    store: &'a crate::store::outbox_debts::OutboxDebtStore,
    row: &'a DebtCandidate,
}

#[async_trait::async_trait]
impl ReauthorizationPort for DebtReauthorizationPort<'_> {
    // formal: no decision — Read the Sandbox belonging to the same debt row.
    async fn owner_sandbox(&self) -> Result<Option<Sandbox>, ReauthorizationReadError> {
        self.store
            .owner_sandbox(self.row)
            .await
            .map_err(|_| ReauthorizationReadError)
    }

    // formal: no decision — Read the original retirement token for the supplied Sandbox.
    async fn retirement_token(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SecretValue>, ReauthorizationReadError> {
        self.grants
            .retirement_token(sandbox)
            .await
            .map_err(|_| ReauthorizationReadError)
    }

    // formal: no decision — Project the exact authority associated with the observed Sandbox and token.
    async fn retirement_authority(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityVersion>, ReauthorizationReadError> {
        self.grants
            .retirement_authority_version(sandbox, token)
            .await
            .map(|observation| observation.map(|observation| observation.version))
            .map_err(|_| ReauthorizationReadError)
    }
}

fn digest<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, CredentialFailure> {
    layer3_adapter::provider_request_digest(&value)
        .map_err(|_| CredentialFailure::Permanent(AttemptError::InvalidPayload))
}

impl CredentialRetirement<'_> {
    /// Called after the durable debt claim commits. The worker owns the
    /// guarded publication and the retry schedule for the returned disposition.
    /// The worker always retires through `retire_with`; this entry without a
    /// qualified token remains for direct effect tests.
    #[cfg(test)]
    pub(crate) async fn retire_credential(
        &self,
        owner: &SubjectId,
        target: &CredentialTarget,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String, CredentialFailure> {
        let mut attempt_revoked = std::collections::BTreeMap::new();
        match self
            .retire_with(
                RetireRequest {
                    owner,
                    target,
                    effect_key,
                    qualified: None,
                    mint_quiescence: None,
                },
                &mut attempt_revoked,
                &NoQuiescenceClock,
                is_current,
            )
            .await?
        {
            RetireOutcome::Receipt { receipt, .. } => Ok(receipt),
            RetireOutcome::Defer { .. } => {
                unreachable!("quiescence deferral requires mint_quiescence")
            }
        }
    }

    /// Retire one target, sending with a reauthorization-qualified token
    /// when one was admitted under the live claim.
    async fn retire_with(
        &self,
        request: RetireRequest<'_>,
        attempt_revoked: &mut direct::AttemptRevocations,
        clock: &dyn QuiescenceClock,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<RetireOutcome, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Permanent, Retry};

        let RetireRequest {
            owner,
            target,
            effect_key,
            qualified,
            mint_quiescence,
        } = request;

        let provider_identity = match target {
            CredentialTarget::Mint {
                provider_identity,
                request_digest,
                ..
            } => {
                if !is_digest(request_digest) {
                    return Err(Permanent(AttemptError::InvalidPayload));
                }
                provider_identity
            }
            CredentialTarget::Key {
                provider_identity,
                provider_key_id,
            } => {
                // Both supplied Sandbox credentials and binding credentials
                // use this local custody namespace rather than issuer key IDs.
                if provider_key_id.starts_with("provided-") {
                    return Err(Permanent(AttemptError::AuthorityMismatch));
                }
                if !valid_provider_key_id(provider_key_id)
                    || matches!(provider_key_id.as_str(), "." | "..")
                {
                    return Err(Permanent(AttemptError::InvalidPayload));
                }
                provider_identity
            }
        };
        if provider_identity != &self.issuer.provider_identity() {
            return Err(Permanent(AttemptError::AuthorityMismatch));
        }
        if !is_current() {
            return Err(CustodyLost);
        }
        let grant = match qualified {
            Some(token) => token.clone(),
            None => self
                .grants
                .token_for(owner)
                .await
                .map_err(|_| Retry(AttemptError::Unavailable))?
                .ok_or(Retry(AttemptError::ReauthorizationRequired))?,
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        let (proof, watch) = match self.settlement {
            CredentialSettlement::Receipts => (
                match target {
                    CredentialTarget::Mint {
                        mint_op_id,
                        request_digest,
                        ..
                    } => {
                        if matches!(mint_op_id.as_str(), "." | "..") {
                            return Err(Permanent(AttemptError::InvalidPayload));
                        }
                        let receipt = self
                            .issuer
                            .retirement_receipt(mint_op_id, owner, request_digest, grant.expose())
                            .await
                            .map_err(issuer_failure)?
                            .ok_or(Retry(AttemptError::ProofUnavailable))?;
                        serde_json::to_vec(&(provider_identity, receipt))
                            .map_err(|_| Permanent(AttemptError::InvalidPayload))?
                    }
                    CredentialTarget::Key {
                        provider_key_id, ..
                    } => {
                        let receipt = self
                            .exact_keys
                            .ok_or(Retry(AttemptError::ProofUnavailable))?
                            .revoke_with_receipt(
                                owner,
                                provider_identity,
                                provider_key_id,
                                &grant,
                                effect_key,
                                is_current,
                            )
                            .await?;
                        match credential_receipt(
                            receipt.provider_identity == *provider_identity,
                            receipt.owner == *owner,
                            receipt.key_id == *provider_key_id,
                            receipt.disposition == ExactKeyDisposition::Pending,
                            valid_provider_key_id(&receipt.receipt_id),
                            receipt.revision,
                        ) {
                            ReceiptDisposition::AuthorityMismatch => {
                                return Err(Permanent(AttemptError::AuthorityMismatch))
                            }
                            ReceiptDisposition::ProofUnavailable => {
                                return Err(Retry(AttemptError::ProofUnavailable))
                            }
                            ReceiptDisposition::Verified => (),
                        }
                        serde_json::to_vec(&receipt)
                            .map_err(|_| Permanent(AttemptError::InvalidPayload))?
                    }
                },
                None,
            ),
            CredentialSettlement::DirectRevocation => match self
                .revoke_directly(
                    DirectContext {
                        owner,
                        provider_identity,
                        target,
                        grant: &grant,
                        mint_quiescence,
                    },
                    attempt_revoked,
                    clock,
                    is_current,
                )
                .await?
            {
                DirectOutcome::Proof { bytes, watch } => (bytes, watch),
                DirectOutcome::Defer {
                    next_attempt_at_ms,
                    anchor_ms,
                } => {
                    return Ok(RetireOutcome::Defer {
                        next_attempt_at_ms,
                        anchor_ms,
                    });
                }
            },
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        Ok(RetireOutcome::Receipt {
            receipt: format!("{:x}", Sha256::digest(proof)),
            watch,
        })
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "credential_direct_tests.rs"]
mod direct_tests;
