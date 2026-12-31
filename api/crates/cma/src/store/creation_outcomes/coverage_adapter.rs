//! The configured coverage certificate, and the timer that closes days and settles expired records.

use super::*;
use cma_core_store::creation_coverage::CreationCoverage;
use cma_core_store::creation_startup::CoverageHealth;

impl CreationOutcomes {
    fn coverage(&self, contain_documents: bool) -> CreationCoverage<'_> {
        CreationCoverage {
            database: &self.database,
            records: &self.records,
            deployment: &self.config.deployment,
            epoch: &self.config.epoch,
            first_day: self.config.first_day,
            held: self.coverage_held,
            contain_documents,
            io_budget: IO_BUDGET,
            driver_error: driver,
            damaged_row: schema::log_held_document,
        }
    }

    pub(super) async fn initialize_coverage(
        &self,
        contain_documents: bool,
    ) -> Result<bool, StoreError> {
        self.coverage(contain_documents).initialize().await
    }

    pub(super) async fn read_coverage_health(
        &self,
        contain_documents: bool,
    ) -> Result<CoverageHealth, StoreError> {
        self.coverage(contain_documents).read_health().await
    }

    pub(crate) fn has_pending_startup_hold(&self) -> bool {
        self.pending_coverage_hold
    }

    pub(crate) async fn persist_startup_hold(&self) -> Result<(), StoreError> {
        if self.pending_coverage_hold {
            self.coverage(self.contain_documents).persist_hold().await?;
        }
        Ok(())
    }

    pub(crate) async fn close_elapsed_days(&self) -> Result<(), StoreError> {
        self.coverage(self.contain_documents)
            .close_elapsed_days()
            .await
    }

    pub(super) async fn admit_day(
        &self,
        day: i64,
        session: &mut ClientSession,
    ) -> Result<Option<DateTime>, mongodb::error::Error> {
        self.coverage(self.contain_documents)
            .admit_day(day, session)
            .await
    }

    pub(super) async fn is_closed(
        &self,
        records: &Collection<Document>,
        period: &contract::KeyPeriod<'_>,
        session: &mut ClientSession,
    ) -> Result<bool, StatusCode> {
        self.coverage(self.contain_documents)
            .is_closed(records, period.epoch, period.day, session)
            .await
            .map_err(unavailable)
    }
}

impl CreationOutcomes {
    pub(crate) fn spawn(
        self: std::sync::Arc<Self>,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut failed_after = None;
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = crate::shutdown::signalled(shutdown.clone()) => break,
                    _ = tick.tick() => {
                        let work = async {
                            if !matches!(tokio::time::timeout(Duration::from_secs(2), self.close_elapsed_days()).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation coverage closure did not complete");
                            }
                            if !matches!(tokio::time::timeout(Duration::from_secs(5), self.settle_expired_unlinked()).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation terminal settlement did not complete");
                            }
                            if !matches!(tokio::time::timeout(Duration::from_secs(5), self.settle_failed_linked(&mut failed_after)).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation failed-operation settlement did not complete");
                            }
                        };
                        tokio::select! {
                            biased;
                            _ = crate::shutdown::signalled(shutdown.clone()) => break,
                            () = work => {}
                        }
                    }
                }
            }
        })
    }
}
