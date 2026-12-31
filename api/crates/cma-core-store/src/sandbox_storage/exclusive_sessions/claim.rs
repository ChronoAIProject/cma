//! Replica-mode desktop claims share the Sandbox's maintenance write fence.
use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
use layer3_adapter::DesktopOwnership;
use mongodb::bson::Document;
use std::time::Duration;

use super::{unavailable, ExclusiveSessionError};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;

pub mod rules;
use rules::{
    exclusive_claim_pause, exclusive_claim_request, exclusive_claim_step, ClaimEnd, ClaimIdentity,
    ClaimStep, PreviousClaim,
};

impl CoreStore {
    /// Claim the exclusive desktop session, or renew the previous claim.
    // formal: core — Refuse a bad request or a foreign lease before any transaction. | cma-runtime-wire and tokio time | The Wire validator judges the previous lease. A claim that takes longer than three seconds is unavailable. | sandbox_storage::exclusive_sessions::claim::rules::exclusive_claim_request
    pub async fn claim_exclusive_desktop(
        &self,
        request: &DesktopSessionRequest,
        previous: Option<&DesktopOwnership>,
        work_query: fn(Document) -> Document,
    ) -> Result<DesktopOwnership, SandboxStoreError> {
        let requested = ClaimIdentity {
            sandbox: request.sandbox_id.as_str(),
            session: &request.session_id,
            runtime: &request.runtime.runtime_id,
            boot: request.runtime.boot_id.as_deref(),
        };
        let retained = previous.map(|lease| PreviousClaim {
            valid: lease.validate().is_ok(),
            identity: ClaimIdentity {
                sandbox: &lease.sandbox_id,
                session: &lease.session_id,
                runtime: &lease.runtime_id,
                boot: lease.boot_id.as_deref(),
            },
        });
        exclusive_claim_request(
            requested,
            retained,
            SandboxStoreError::InvalidTransaction("invalid desktop claim request"),
            SandboxStoreError::Conflict,
        )?;
        // The receiver challenge bounds the caller's whole operation as well.
        tokio::time::timeout(
            Duration::from_secs(3),
            self.claim_with_retries(request, previous, work_query),
        )
        .await
        .map_err(|_| unavailable())?
    }

    // formal: core — Repeat a claim that may run again after the pause of its attempt, and end in Conflict after the last one. | tokio time | Every finished attempt is returned as it is. | sandbox_storage::exclusive_sessions::claim::rules::exclusive_claim_pause
    async fn claim_with_retries(
        &self,
        request: &DesktopSessionRequest,
        previous: Option<&DesktopOwnership>,
        work_query: fn(Document) -> Document,
    ) -> Result<DesktopOwnership, SandboxStoreError> {
        let mut attempt = 0;
        while let Some(pause) = exclusive_claim_pause(attempt) {
            let step = self.claim_once(request, previous, work_query).await?;
            if let ClaimStep::Finished(result) = step {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(pause)).await;
            attempt += 1;
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Run one claim transaction and judge how it ended. | MongoDB driver | The kit reads the labels of the driver's errors. The commit of a failed claim was never sent, the driver hides an error of the server in its abort call, and an error of the call itself is only logged. A transaction that cannot start is unavailable. | sandbox_storage::exclusive_sessions::claim::rules::exclusive_claim_step
    async fn claim_once(
        &self,
        request: &DesktopSessionRequest,
        previous: Option<&DesktopOwnership>,
        work_query: fn(Document) -> Document,
    ) -> Result<ClaimStep<DesktopOwnership, SandboxStoreError>, SandboxStoreError> {
        let mut session = self
            .sandbox_sessions()
            .client()
            .start_session()
            .await
            .map_err(|_| unavailable())?;
        start_transaction(&mut session)
            .await
            .map_err(|_| unavailable())?;
        let result = self
            .claim_exclusive_desktop_in(request, previous, &mut session, work_query)
            .await;
        let end = match result {
            Ok(authority) => {
                let resolution = commit_transaction(&mut session).await;
                match &resolution {
                    CommitOutcome::Committed => {
                        tracing::debug!(renewal = previous.is_some(), "desktop claim committed");
                    }
                    CommitOutcome::Retry(_) => {}
                    CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                        // Never replay an uncertain acquisition. An unobserved claim
                        // expires; no runtime socket is opened without acknowledged authority.
                        tracing::warn!("desktop claim commit uncertain or unavailable");
                    }
                }
                ClaimEnd::Sent(authority, resolution)
            }
            Err(error) => {
                if session.abort_guarded().await.is_err() {
                    tracing::warn!("desktop claim transaction abort unavailable");
                }
                match error {
                    ExclusiveSessionError::Domain(error) => ClaimEnd::Refused(error),
                    ExclusiveSessionError::Driver(error) => ClaimEnd::Driver {
                        transient: is_transient(&error),
                    },
                }
            }
        };
        Ok(exclusive_claim_step(end, unavailable()))
    }
}
