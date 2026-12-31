//! Creation requests in the words of the public contract: their admission, refusal and lookup.

use super::*;
use cma_core_store::account_fence::AccountDeletionFence;
use cma_core_store::creation_requests::{
    rules::{CreationOutcome, CreationPeriod, CreationRefusal, CreationStart},
    AdmittedOperation, CreationRequest, CreationRequests, StoredCode,
};
use legacy_adapter::{legacy_operation, legacy_request, reason};

struct AccountFence;

#[async_trait::async_trait]
impl AccountDeletionFence for AccountFence {
    async fn fence_subject_in_session(
        &self,
        database: &Database,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        super::super::account_deletions::fence_subject_in_session(database, subject, session).await
    }
}

fn status(refusal: CreationRefusal) -> StatusCode {
    match refusal {
        CreationRefusal::Invalid => StatusCode::BAD_REQUEST,
        CreationRefusal::Conflict => StatusCode::CONFLICT,
        CreationRefusal::Forbidden => StatusCode::FORBIDDEN,
        CreationRefusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn identity_refusal(error: contract::IdentityError) -> CreationRefusal {
    match error {
        contract::IdentityError::Invalid => CreationRefusal::Invalid,
        contract::IdentityError::Mismatch => CreationRefusal::Conflict,
    }
}

fn request<'a>(identity: &'a Identity<'_>) -> CreationRequest<'a> {
    let period = identity.period().map_err(identity_refusal);
    CreationRequest {
        operation: legacy_operation(identity.operation),
        owner: identity.owner,
        deployment: identity.deployment,
        key: identity.key,
        record_id: record_id(identity),
        identity: identity.digest(),
        period: period.map(|period| {
            period.map(|period| CreationPeriod {
                epoch: period.epoch,
                day: period.day,
            })
        }),
    }
}

fn started(start: CreationStart<CreationFence>) -> Begin {
    match start {
        CreationStart::Acquired(fence) => Begin::Acquired(fence),
        CreationStart::Existing { operation_id } => Begin::Existing {
            operation_id,
            cached_response: None,
        },
        CreationStart::Closed => Begin::Closed,
    }
}

fn outcome(identity: &str, found: CreationOutcome<RefusalCode>) -> Outcome {
    match found {
        CreationOutcome::Created {
            generation,
            sandbox_id,
            operation_id,
        } => Outcome::created(identity, &generation, sandbox_id, operation_id),
        CreationOutcome::Refused {
            generation,
            code,
            operation_id,
        } => Outcome::refused(identity, &generation, code, operation_id),
        CreationOutcome::NeverReceived { epoch, day } => {
            let period = contract::KeyPeriod { epoch: &epoch, day };
            Outcome::never_received(identity, &period)
        }
        CreationOutcome::InProgress { operation_id } => Outcome::InProgress { operation_id },
        CreationOutcome::Unknown(gap) => Outcome::Unknown {
            reason: reason(gap),
        },
    }
}

pub(super) fn outcome_name(result: &Result<Outcome, StatusCode>) -> &'static str {
    match result {
        Ok(Outcome::Created { .. }) => "created",
        Ok(Outcome::Refused { .. }) => "refused",
        Ok(Outcome::NeverReceived { .. }) => "never_received",
        Ok(Outcome::InProgress { .. }) => "in_progress",
        Ok(Outcome::Unknown { .. }) => "unknown",
        Err(_) => "error",
    }
}

/// Read a stored lifecycle operation together with the request that it was admitted with.
fn admitted_operation(
    identity: &Identity<'_>,
    payload: &AgentLifecycleCreateRequest,
    row: Document,
) -> Result<Option<AdmittedOperation>, CreationRefusal> {
    use super::super::agent_lifecycle_operations::LifecycleRecord;
    use crate::agent_lifecycle::payload_digest;

    let unreadable = |_| CreationRefusal::Unavailable;
    let operation: LifecycleRecord =
        mongodb::bson::deserialize_from_document(row).map_err(|_| CreationRefusal::Unavailable)?;
    let (Some(wire), Some(fence)) = (operation.creation_wire, operation.creation_fence) else {
        return Ok(None);
    };
    let original = Identity {
        wire_digest: &wire.digest,
        ..*identity
    };
    let period = original.period().ok().flatten();
    let first = payload_digest(&operation.input.request).map_err(unreadable);
    let asked = payload_digest(payload).map_err(unreadable);
    Ok(Some(AdmittedOperation {
        fence,
        period: period.map(|period| (period.epoch.to_owned(), period.day)),
        identity: original.digest(),
        payload_differs: first.and_then(|first| asked.map(|asked| first != asked)),
        deployment: wire.deployment,
    }))
}

impl CreationOutcomes {
    fn requests(&self) -> CreationRequests<'_> {
        CreationRequests {
            coverage: self.coverage(self.contain_documents),
            legacy: self.legacy_rows(),
            accounts: &AccountFence,
            deletions: super::super::account_deletions::RECORDS,
            hash: contract::hash_fields,
        }
    }

    pub(super) async fn start(&self, identity: &Identity<'_>) -> Result<Begin, StatusCode> {
        let request = request(identity);
        let start = self.requests().begin::<RefusalCode>(&request).await;
        self.recover_cached(identity, started(start.map_err(status)?))
            .await
    }

    #[cfg(test)]
    pub(super) async fn begin_transaction(
        &self,
        identity: &Identity<'_>,
        session: &mut ClientSession,
    ) -> Result<Begin, StatusCode> {
        let request = request(identity);
        self.requests()
            .begin_in_transaction::<RefusalCode>(&request, session)
            .await
            .map(started)
            .map_err(unavailable)
    }

    pub(super) async fn settle_validation(
        &self,
        identity: &Identity<'_>,
        refusal: ValidationRefusal,
    ) -> Result<(), StatusCode> {
        let request = request(identity);
        let enabled = self.validation_settlement_enabled();
        let code = StoredCode {
            code: RefusalCode::CreationFailed,
            text: RefusalCode::CreationFailed.code(),
        };
        self.requests()
            .settle_validation(enabled, &request, &refusal, code)
            .await
            .map_err(status)
    }

    pub(super) async fn resolve(
        &self,
        identity: &Identity<'_>,
        query: &LookupRequest,
    ) -> Result<Outcome, StatusCode> {
        let request = request(identity);
        let found = self
            .requests()
            .lookup(&request, legacy_request(identity, query))
            .await
            .map_err(status)?;
        Ok(outcome(&request.identity, found))
    }

    pub(super) async fn admitted_payload_differs(
        &self,
        identity: &Identity<'_>,
        payload: &AgentLifecycleCreateRequest,
    ) -> Result<bool, StatusCode> {
        let request = request(identity);
        self.requests()
            .admitted_payload_differs::<RefusalCode>(&request, |row| {
                admitted_operation(identity, payload, row)
            })
            .await
            .map_err(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_core_store::creation_legacy::LegacyGap;

    #[test]
    fn every_answer_keeps_its_public_status_and_words() {
        for (refusal, public) in [
            (CreationRefusal::Invalid, StatusCode::BAD_REQUEST),
            (CreationRefusal::Conflict, StatusCode::CONFLICT),
            (CreationRefusal::Forbidden, StatusCode::FORBIDDEN),
            (
                CreationRefusal::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            assert_eq!(status(refusal), public);
        }
        for (error, refusal) in [
            (contract::IdentityError::Invalid, CreationRefusal::Invalid),
            (contract::IdentityError::Mismatch, CreationRefusal::Conflict),
        ] {
            assert_eq!(identity_refusal(error), refusal);
        }
        let (code, generation) = (RefusalCode::CreationFailed, || "generation".to_owned());
        let period = contract::KeyPeriod {
            epoch: "epoch",
            day: 7,
        };
        for (found, public) in [
            (
                CreationOutcome::Created {
                    generation: generation(),
                    sandbox_id: "sbx_a".into(),
                    operation_id: Some("operation".into()),
                },
                Outcome::created(
                    "identity",
                    "generation",
                    "sbx_a".into(),
                    Some("operation".into()),
                ),
            ),
            (
                CreationOutcome::Refused {
                    generation: generation(),
                    code,
                    operation_id: None,
                },
                Outcome::refused("identity", "generation", code, None),
            ),
            (
                CreationOutcome::NeverReceived {
                    epoch: "epoch".into(),
                    day: 7,
                },
                Outcome::never_received("identity", &period),
            ),
            (
                CreationOutcome::InProgress { operation_id: None },
                Outcome::InProgress { operation_id: None },
            ),
            (
                CreationOutcome::Unknown(LegacyGap::RecoveryRequired),
                Outcome::Unknown {
                    reason: contract::UnknownReason::RecoveryRequired,
                },
            ),
        ] {
            assert_eq!(outcome("identity", found), public);
        }
    }

    #[test]
    fn a_request_names_its_proof_and_its_period() {
        let owner = SubjectId::new("owner");
        let identity = Identity {
            owner: &owner,
            deployment: "deployment",
            operation: Operation::AgentBootstrap,
            key: "an old key",
            algorithm: contract::Algorithm::Sha256Wire,
            wire_digest: "digest",
        };
        let request = request(&identity);
        assert_eq!(request.record_id, record_id(&identity));
        assert_eq!(request.identity, identity.digest());
        assert_eq!(request.period, Ok(None));
    }
}
