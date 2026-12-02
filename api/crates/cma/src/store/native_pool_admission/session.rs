use super::{unavailable, MongoNativePoolAdmission};
use crate::store::member_write_diagnostics::driver_code;
use crate::store::sandbox_mongo::{start_transaction_with_phase, WorkFenceAbort};
use mongodb::ClientSession;

pub(super) struct SessionStartFailure {
    pub(super) phase: &'static str,
    pub(super) code: Option<i32>,
    pub(super) confirmed_fence_abort: bool,
}

impl MongoNativePoolAdmission {
    pub(in crate::store) async fn session(&self) -> layer3_adapter::Result<ClientSession> {
        self.open_session(WorkFenceAbort::BestEffort)
            .await
            .map_err(|failure| {
                tracing::info!(
                    phase = failure.phase,
                    driver_code = failure.code,
                    "Native pool admission transaction could not open"
                );
                unavailable()
            })
    }

    pub(super) async fn open_session(
        &self,
        work_fence_abort: WorkFenceAbort,
    ) -> Result<ClientSession, SessionStartFailure> {
        let mut session = self
            .database
            .client()
            .start_session()
            .await
            .map_err(|error| SessionStartFailure {
                phase: "client_session",
                code: driver_code(&error),
                confirmed_fence_abort: false,
            })?;
        start_transaction_with_phase(&mut session, work_fence_abort)
            .await
            .map_err(|failure| SessionStartFailure {
                phase: failure.phase,
                code: driver_code(&failure.error),
                confirmed_fence_abort: failure.confirmed_fence_abort,
            })?;
        Ok(session)
    }
}
