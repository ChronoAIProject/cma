use cma_conversation_service::{
    sandbox_control_scheduler::{SandboxScheduleHost, SandboxSchedulerWork},
    sandbox_scheduler_rules::SandboxWait,
};
use layer2_core::diagnostic_context::DiagnosticContext;
use std::sync::Arc;
use std::time::Duration;

use layer2_core::ids::SandboxCommandId;
use layer2_core::sandbox::control::{SandboxControlError, SandboxControlWorker};
use layer2_core::sandbox::store::{Page, PageRequest};
use tokio::sync::watch;
use tokio::task::JoinHandle;

#[cfg(test)]
use cma_conversation_service::sandbox_control_scheduler::PAGE_SIZE;

pub(crate) struct SandboxControlScheduler {
    worker: Arc<dyn SandboxControlScheduleWork>,
    interval: Duration,
    concurrency: usize,
    drain_timeout: Duration,
}

#[async_trait::async_trait]
trait SandboxControlScheduleWork: Send + Sync {
    async fn discover(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxCommandId>, SandboxControlError>;
    async fn run_one(&self, id: &SandboxCommandId) -> Result<(), SandboxControlError>;
}

#[async_trait::async_trait]
impl SandboxControlScheduleWork for SandboxControlWorker {
    async fn discover(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxCommandId>, SandboxControlError> {
        let page = DiagnosticContext::background("sandbox_control_scheduler")
            .with_phase("discovery")
            .scope(self.discover(page))
            .await?;
        Ok(Page {
            items: page
                .items
                .into_iter()
                .map(|record| record.envelope.command_id)
                .collect(),
            next: page.next,
        })
    }

    async fn run_one(&self, id: &SandboxCommandId) -> Result<(), SandboxControlError> {
        DiagnosticContext::background("sandbox_control_scheduler")
            .with_phase("execution")
            .scope(self.run_one(id))
            .await
    }
}

impl SandboxControlScheduler {
    pub(crate) fn new(worker: Arc<SandboxControlWorker>) -> Self {
        Self {
            worker,
            interval: Duration::from_secs(1),
            concurrency: 8,
            drain_timeout: Duration::from_secs(3),
        }
    }

    #[cfg(test)]
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.spawn_supervised(
            shutdown,
            crate::worker_supervision::Workers::new().get("sandbox_commands"),
        )
    }

    pub(crate) fn spawn_supervised(
        self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let interval = self.interval;
        let drain_timeout = self.drain_timeout;
        let host = Arc::new(CmaSchedulerHost(self.worker));
        let work = SandboxSchedulerWork::new(host, self.concurrency);
        crate::worker_supervision::spawn(
            work,
            activity,
            shutdown,
            move |work, activity, shutdown| Box::pin(work.run(activity, shutdown, interval)),
            move |work| Box::pin(work.drain(drain_timeout)),
        )
    }
}

struct CmaSchedulerHost(Arc<dyn SandboxControlScheduleWork>);

impl SandboxScheduleHost for CmaSchedulerHost {
    type Activity = crate::worker_supervision::Activity;
    type Telemetry = crate::telemetry::worker::Worker;

    async fn discover(
        &self,
        activity: Option<Self::Activity>,
        page: &PageRequest,
    ) -> Result<Page<SandboxCommandId>, SandboxControlError> {
        crate::worker_supervision::discover(
            activity,
            self.0.discover(page),
            SandboxControlError::Unavailable,
        )
        .await
    }

    async fn run_one(&self, id: &SandboxCommandId) -> Result<(), SandboxControlError> {
        self.0.run_one(id).await
    }

    fn start_telemetry() -> Self::Telemetry {
        crate::telemetry::worker::Worker::start("sandbox_commands")
    }

    fn observe_wait(
        activity: &Self::Activity,
        telemetry: &Self::Telemetry,
        interval: Duration,
        waiting: SandboxWait,
        queued: usize,
        in_flight: usize,
    ) {
        activity.waiting(
            interval,
            match waiting {
                SandboxWait::ExecutionSlots => "execution_slots",
                SandboxWait::Discovery => "discovery",
                SandboxWait::IdleScan => "idle_scan",
            },
        );
        telemetry.heartbeat();
        telemetry.queue(queued, in_flight);
    }

    fn scheduled(activity: &Self::Activity) {
        activity.scheduled();
    }

    fn completed(phase: &'static str, outcome: &'static str) {
        crate::telemetry::worker::completed("sandbox_commands", phase, outcome);
    }
}

#[cfg(test)]
#[path = "sandbox_scheduler_tests.rs"]
mod tests;
