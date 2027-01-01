//! Retained revocation sweep using CMA's existing worker supervisor.

use std::future::Future;
use std::time::Duration;

use cma_conversation_service::resource_revocation::sweep::{self, SweepHost};
use futures_util::future::BoxFuture;
use tokio::{sync::watch, task::JoinHandle};

use crate::worker_supervision::{self, Activity, Reconciliation};

use super::{ExecutionError, ExecutionResult, PendingPage};

#[cfg(test)]
pub(super) use sweep::{SweepEvent, SweepWork};

pub(super) type RevocationSweep = sweep::RevocationSweep<Host>;

pub(super) struct Host;

impl SweepHost for Host {
    type Activity = Activity;
    type Reconciliation = Reconciliation;

    fn discover(
        activity: Option<Self::Activity>,
        read: impl Future<Output = ExecutionResult<PendingPage>> + Send,
        timeout: ExecutionError,
    ) -> impl Future<Output = ExecutionResult<PendingPage>> + Send {
        worker_supervision::discover(activity, read, timeout)
    }

    fn reconciliation(activity: &Activity) -> Reconciliation {
        activity.reconciliation()
    }

    fn waiting(activity: &Activity, interval: Duration, reason: &'static str) {
        activity.waiting(interval, reason);
    }

    fn scheduled(activity: &Activity) {
        activity.scheduled();
    }

    fn supervise<Run, Drain>(
        owned: RevocationSweep,
        activity: Activity,
        shutdown: watch::Receiver<bool>,
        run: Run,
        drain: Drain,
    ) -> JoinHandle<()>
    where
        Run: for<'a> FnMut(
                &'a mut RevocationSweep,
                Activity,
                watch::Receiver<bool>,
            ) -> BoxFuture<'a, ()>
            + Send
            + 'static,
        Drain: for<'a> FnOnce(&'a mut RevocationSweep) -> BoxFuture<'a, ()> + Send + 'static,
    {
        worker_supervision::spawn(owned, activity, shutdown, run, drain)
    }
}
