use super::answer_dispatch::{AnswerDispatch, ArmGuard, DispatchBoundary};
use super::live_scope::Scope;
use super::{dispatcher::current_target, Authority, ExecutionError, Journal, Lease};
use crate::{
    delivery::gate::{AttemptPermit, GateRefusal, RouteTicket, SendGate},
    ingress::routing_store::{AdmittedPlan, StoredTarget},
};
use futures_util::future::BoxFuture;
use std::sync::Arc;
use tokio::time::{Duration, Instant};

pub(super) const SEND_WINDOW: Duration = Duration::from_secs(20);
pub(super) struct DeliveryGate {
    journal: Journal,
    lease: Lease,
    authority: Arc<dyn Authority>,
    plan: AdmittedPlan,
    target: StoredTarget,
    channel_version: u64,
    destination: Option<super::DefaultDestination>,
    origin_webhook: Option<crate::delivery::destination::WebhookDestination>,
    deadline: Instant,
    boundary: DispatchBoundary,
    scope: Option<Arc<Scope>>,
    acknowledgement_attempt: Option<AcknowledgementAttempt>,
}
impl DeliveryGate {
    pub fn new(
        journal: Journal,
        lease: &Lease,
        authority: Arc<dyn Authority>,
        plan: AdmittedPlan,
        target: StoredTarget,
        channel_version: u64,
        destination: Option<super::DefaultDestination>,
    ) -> Arc<Self> {
        Arc::new(Self {
            journal,
            lease: lease.clone(),
            authority,
            plan,
            target,
            channel_version,
            destination,
            origin_webhook: None,
            deadline: Instant::now() + SEND_WINDOW,
            boundary: DispatchBoundary::default(),
            scope: None,
            acknowledgement_attempt: None,
        })
    }
    pub fn with_origin_webhook(
        mut self: Arc<Self>,
        destination: crate::delivery::destination::WebhookDestination,
    ) -> Arc<Self> {
        // Only the constructor's unshared result uses this builder.
        Arc::get_mut(&mut self)
            .expect("unshared delivery gate")
            .origin_webhook = Some(destination);
        self
    }
    pub fn with_scope(mut self: Arc<Self>, scope: Arc<Scope>) -> Arc<Self> {
        Arc::get_mut(&mut self).expect("unshared gate").scope = Some(scope);
        self
    }
    pub(super) fn with_acknowledgement_attempt(
        mut self: Arc<Self>,
        id: String,
        kind: &'static str,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("unshared gate")
            .acknowledgement_attempt = Some(AcknowledgementAttempt {
            id,
            kind,
            guard: ArmGuard::default(),
        });
        self
    }
    pub(super) fn boundary(&self) -> &DispatchBoundary {
        &self.boundary
    }
    pub(super) fn close_dispatch(&self) -> AnswerDispatch {
        self.boundary.close()
    }
    pub(super) fn close_deferred(&self) -> AnswerDispatch {
        self.boundary.close_deferred()
    }
    pub(super) fn live(&self) -> bool {
        let lease = self
            .scope
            .as_ref()
            .map(|s| s.execution())
            .unwrap_or_else(|| self.lease.clone());
        let now = (self.journal.clock)();
        !self.boundary.is_closed()
            && self.scope.as_ref().is_none_or(|s| s.live())
            && Instant::now() < self.deadline
            && lease.state.ownership.until > now
            && lease.state.event_expires_at > now
            && lease.state.retained_until > now
    }
    async fn check(&self) -> Result<(), GateRefusal> {
        if !self.live() {
            return Err(refused());
        }
        self.journal
            .require_reply_open(&self.plan, &self.target)
            .await
            .map_err(|_| refused())?;
        let current = current_target(self.authority.as_ref(), &self.plan, &self.target)
            .await
            .map_err(|_| refused())?;
        if current.version != self.channel_version
            || self.origin_webhook.as_ref().is_some_and(|destination| {
                !crate::delivery::local_stream::webhook_authorized(&current, destination)
            })
            || self
                .destination
                .as_ref()
                .is_some_and(|destination| !destination.authorized(&current))
        {
            return Err(refused());
        }
        if let Some(scope) = &self.scope {
            scope.guard().await.map_err(|_| refused())?;
        } else {
            self.journal
                .guard(&self.lease)
                .await
                .map_err(|_: ExecutionError| refused())?;
        }
        if !self.live() {
            return Err(refused());
        }
        Ok(())
    }
}
impl SendGate for DeliveryGate {
    fn enter_route<'a>(
        &'a self,
        _route: &'a str,
    ) -> BoxFuture<'a, Result<RouteTicket, GateRefusal>> {
        Box::pin(async move {
            self.check().await?;
            Ok(RouteTicket::empty())
        })
    }
    fn attempt<'a>(&'a self) -> BoxFuture<'a, Result<AttemptPermit, GateRefusal>> {
        Box::pin(async move {
            self.check().await?;
            if let Some(attempt) = &self.acknowledgement_attempt {
                attempt
                    .guard
                    .arm_once(refused, || async {
                        if !self.live() {
                            return Err(refused());
                        }
                        // A fresh nonce distinguishes a lost write receipt
                        // from a marker already claimed by another worker.
                        self.journal
                            .write_fenced(
                                &self.lease.partition,
                                &attempt.id,
                                &self.plan.identity.owner,
                                self.plan.retained_until,
                                &(attempt.kind, uuid::Uuid::new_v4()),
                                None,
                            )
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                tracing::debug!(
                                    ?error,
                                    "readiness acknowledgement attempt unavailable"
                                );
                                refused()
                            })
                    })
                    .await?;
                if !self.live() {
                    return Err(refused());
                }
            }
            Ok(AttemptPermit::empty())
        })
    }
    fn commit(&self) -> bool {
        self.live()
            && self
                .acknowledgement_attempt
                .as_ref()
                .is_none_or(|attempt| attempt.guard.is_armed())
            && self.boundary.commit()
    }
    fn progress(&self) {}

    fn authorize_webhook<'a>(
        &'a self,
        url: &'a str,
        secret: &'a cmaeg_core::channel::Secret,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            if self.check().await.is_err() {
                return false;
            }
            current_target(self.authority.as_ref(), &self.plan, &self.target)
                .await
                .is_ok_and(|current| {
                    crate::delivery::local_stream::webhook_secret_authorized(&current, url, secret)
                })
        })
    }
}

struct AcknowledgementAttempt {
    id: String,
    kind: &'static str,
    guard: ArmGuard,
}
fn refused() -> GateRefusal {
    GateRefusal {
        reason: "delivery_authority_expired",
        retry_after: None,
    }
}
/// Dropping the owner (including cancellation) disables any still-queued send.
pub(super) struct CancelSend(pub Arc<DeliveryGate>);
impl Drop for CancelSend {
    fn drop(&mut self) {
        self.0.close_dispatch();
    }
}
