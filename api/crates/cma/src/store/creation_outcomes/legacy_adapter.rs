//! Creation lookups in the rows from before the certificate, in the words of the public contract.

use super::*;
use cma_core_store::creation_legacy::{
    LegacyCreation, LegacyGap, LegacyOperation, LegacyOutcome, LegacyRefusal, LegacyRequest,
    WireAlgorithm,
};
use contract::{Algorithm, UnknownReason};
use reads::unknown;

fn status(refusal: LegacyRefusal) -> StatusCode {
    match refusal {
        LegacyRefusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        LegacyRefusal::Conflict => StatusCode::CONFLICT,
    }
}

fn reason(gap: LegacyGap) -> UnknownReason {
    match gap {
        LegacyGap::NoDurableEvidence => UnknownReason::NoDurableEvidence,
        LegacyGap::FingerprintUnavailable => UnknownReason::LegacyFingerprintUnavailable,
        LegacyGap::GenerationAmbiguous => UnknownReason::GenerationAmbiguous,
        LegacyGap::RecoveryRequired => UnknownReason::RecoveryRequired,
        LegacyGap::CoverageUnavailable => UnknownReason::CoverageUnavailable,
    }
}

fn legacy_operation(operation: Operation) -> LegacyOperation {
    match operation {
        Operation::Sandbox => LegacyOperation::Sandbox,
        Operation::AgentBootstrap => LegacyOperation::AgentBootstrap,
    }
}

fn wire_algorithm(algorithm: Algorithm) -> WireAlgorithm {
    match algorithm {
        Algorithm::NyxidWire => WireAlgorithm::Nyxid,
        Algorithm::Sha256Wire => WireAlgorithm::Sha256,
    }
}

impl CreationOutcomes {
    fn legacy_rows(&self) -> LegacyCreation {
        LegacyCreation {
            claims: super::super::operation::OPERATIONS,
            operations: super::super::agent_lifecycle_operations::COLLECTION,
            custody: self.config.legacy_custody,
            io_budget: IO_BUDGET,
            work_version: super::super::work_schema::require,
        }
    }

    pub(super) async fn legacy(
        &self,
        snapshot: &Database,
        identity: &Identity<'_>,
        query: &LookupRequest,
        session: &mut ClientSession,
    ) -> Result<Outcome, StatusCode> {
        let request = LegacyRequest {
            operation: legacy_operation(identity.operation),
            algorithm: wire_algorithm(identity.algorithm),
            owner: identity.owner.as_str(),
            key: identity.key,
            deployment: identity.deployment,
            wire_digest: identity.wire_digest,
            claim_id: query.claim_id.as_deref(),
            operation_id: query.operation_id.as_deref(),
        };
        let outcome = self.legacy_rows().resolve(snapshot, request, session).await;
        Ok(match outcome.map_err(status)? {
            LegacyOutcome::Gap(gap) => unknown(reason(gap)),
            LegacyOutcome::Created {
                reference,
                sandbox_id,
                operation_id,
            } => Outcome::created(&identity.digest(), &reference, sandbox_id, operation_id),
            LegacyOutcome::InProgress { operation_id } => Outcome::InProgress { operation_id },
        })
    }

    pub(super) async fn recover_cached(
        &self,
        identity: &Identity<'_>,
        begin: Begin,
    ) -> Result<Begin, StatusCode> {
        if identity.operation != Operation::Sandbox || !matches!(begin, Begin::Existing { .. }) {
            return Ok(begin);
        }
        let mut session = self
            .database
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        let cached = self
            .legacy_rows()
            .cached_response(
                &self.database,
                identity.owner.as_str(),
                identity.key,
                &mut session,
            )
            .await
            .map_err(status)?;
        Ok(match cached {
            None => begin,
            Some(cached_response) => Begin::Existing {
                operation_id: None,
                cached_response,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_of_the_public_contract_keeps_its_meaning() {
        for (public, stored) in [
            (Operation::Sandbox, LegacyOperation::Sandbox),
            (Operation::AgentBootstrap, LegacyOperation::AgentBootstrap),
        ] {
            assert_eq!(legacy_operation(public), stored);
        }
        for (public, stored) in [
            (Algorithm::NyxidWire, WireAlgorithm::Nyxid),
            (Algorithm::Sha256Wire, WireAlgorithm::Sha256),
        ] {
            assert_eq!(wire_algorithm(public), stored);
        }
        for (gap, public) in [
            (
                LegacyGap::NoDurableEvidence,
                UnknownReason::NoDurableEvidence,
            ),
            (
                LegacyGap::FingerprintUnavailable,
                UnknownReason::LegacyFingerprintUnavailable,
            ),
            (
                LegacyGap::GenerationAmbiguous,
                UnknownReason::GenerationAmbiguous,
            ),
            (LegacyGap::RecoveryRequired, UnknownReason::RecoveryRequired),
            (
                LegacyGap::CoverageUnavailable,
                UnknownReason::CoverageUnavailable,
            ),
        ] {
            assert_eq!(reason(gap), public);
        }
        assert_eq!(
            status(LegacyRefusal::Unavailable),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(status(LegacyRefusal::Conflict), StatusCode::CONFLICT);
    }
}
