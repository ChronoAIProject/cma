//! Notifications accelerate local work; Mongo leases and records stay authoritative.
use crate::{
    report_submission_rules::{
        completion_action, retry_submission, wait_for_submission, CompletionAction, CompletionEvent,
    },
    sandbox_metrics::{MetricsError, Report, ReportQuery, ReportStatus, Result, Scope},
};
use std::{future::Future, time::Duration};
use tokio::sync::{broadcast, watch};

const FIRST_RESPONSE_WAIT: Duration = Duration::from_secs(1);
const DURABLE_READ_RESERVE: Duration = Duration::from_millis(250);

pub struct ReportNotifications {
    work: watch::Sender<()>,
    finished: broadcast::Sender<String>,
}

impl Default for ReportNotifications {
    // formal: no decision — Initialize the original wake and bounded completion channels.
    fn default() -> Self {
        Self {
            work: watch::channel(()).0,
            finished: broadcast::channel(16).0,
        }
    }
}

impl ReportNotifications {
    // formal: no decision — Publish the wake notification to the existing watch channel.
    pub fn wake(&self) {
        self.work.send_replace(());
    }

    // formal: no decision — Publish only the committed report ID; Tokio reports whether a local receiver exists.
    pub fn finished(&self, id: &str) {
        // Completion is durable before notification. No listeners is normal
        // when the requesting client disconnected or already received a 202.
        if self.finished.send(id.into()).is_err() {
            tracing::debug!(target: "cma::store::usage_reports::submission",
                report_id = id,
                "sandbox report finished without local waiters"
            );
        }
    }

    // formal: no decision — Subscribe to this report worker's original wake channel.
    pub fn report_work(&self) -> watch::Receiver<()> {
        self.work.subscribe()
    }

    // formal: no decision — Read the Tokio channel's local worker count.
    pub fn worker_count(&self) -> usize {
        self.work.receiver_count()
    }

    // formal: core — Apply the proved retry, wait and completion rules to the Tokio clock and receiver. | report_submission_rules::retry_submission | report_submission_rules::wait_for_submission | report_submission_rules::completion_action
    pub async fn submit_with_completion<Admission, Read>(
        &self,
        scope: Scope,
        query: ReportQuery,
        at: u64,
        mut admit_report: impl FnMut(Scope, ReportQuery, u64) -> Admission,
        read: impl FnOnce(Scope, String) -> Read,
    ) -> Result<Report>
    where
        Admission: Future<Output = Result<Report>>,
        Read: Future<Output = Result<Report>>,
    {
        let started = tokio::time::Instant::now();
        let deadline = started + FIRST_RESPONSE_WAIT;
        // Subscribe before admission so even a very fast worker cannot finish
        // between submitting the job and registering its waiter.
        let mut finished = self.finished.subscribe();
        for attempt in 0..3 {
            let admission = admit_report(scope.clone(), query.clone(), at).await;
            if let Some(delay) = retry_submission(admission.as_ref().err(), attempt) {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                continue;
            }
            let report = admission?;
            let report = if wait_for_submission(
                matches!(report.status, ReportStatus::Pending),
                self.worker_count(),
            ) {
                let completion = async {
                    // A worker on another replica cannot notify this process.
                    // Make one durable status read near the response deadline,
                    // reserving its final 250 ms for the isolated Mongo pool.
                    let probe_at = deadline - DURABLE_READ_RESERVE;
                    loop {
                        let event = tokio::select! {
                            event = finished.recv() => Some(event),
                            _ = tokio::time::sleep_until(probe_at) => None,
                        };
                        let happened = match &event {
                            Some(Ok(id)) => CompletionEvent::Report(id),
                            Some(Err(broadcast::error::RecvError::Lagged(_))) => {
                                CompletionEvent::Lagged
                            }
                            Some(Err(broadcast::error::RecvError::Closed)) => {
                                CompletionEvent::Closed
                            }
                            None => CompletionEvent::ProbeDeadline,
                        };
                        match completion_action(happened, &report.report_id) {
                            CompletionAction::Wait => continue,
                            CompletionAction::Read => break,
                            CompletionAction::Unavailable => return Err(MetricsError::Unavailable),
                        }
                    }
                    read(scope.clone(), report.report_id.clone()).await
                };
                match tokio::time::timeout_at(deadline, completion).await {
                    Ok(result) => result?,
                    // No DB connection or transaction is held while waiting.
                    // Slow jobs retain the usual poll path.
                    Err(_) => report,
                }
            } else {
                report
            };
            tracing::info!(target: "cma::store::usage_reports::submission",
                report_id = %report.report_id,
                status = ?report.status,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "sandbox report submission completed"
            );
            return Ok(report);
        }
        Err(MetricsError::Unavailable)
    }
}
