//! Same-epoch renewal against a port of the runtime's owner gate.
use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::agent_manager::takeover::receiver_gate_port::{GateEvent, ReceiverGatePort};
use crate::sandbox::worker::fenced_timeout::{OperationResource, ProviderObjectVersion};
use cma_operation_runner::{receiver_renewal::renewal_lead_ms, routing::takeover_scope_contains};
use layer2_core::agent_ownership::{ConfirmedMembership, Member, Membership, MembershipUpdate};
use layer2_core::{
    agent_ownership::PROTOCOL_VERSION,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        RuntimeBinding, SandboxStatus,
    },
    DeterministicKeyTree,
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};
use tokio::sync::Notify;

use crate::agent_manager::takeover::tests::home;

/// When the Runner starts the renewal of this lease.
fn renewal_due(valid_until: Instant, lease: SandboxReceiverLease) -> Instant {
    valid_until - Duration::from_millis(renewal_lead_ms(lease))
}

const BOOT: &str = "cccccccccccccccccccccccccccccccc";
const GRANT: Duration = Duration::from_secs(3);
const LEASE: Duration = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    member: String,
    epoch: u64,
    write_fence: u64,
    expires_at: Instant,
}

/// The durable grant row, with the reservation and same-epoch renewal rules
/// of the Mongo store, and hooks that lose the grant at chosen points.
struct Grants {
    parent: Sandbox,
    row: Mutex<Row>,
    admitted: Mutex<Option<OperationContext>>,
    admission_reads: AtomicUsize,
    fail_epoch_read: bool,
    fail_renewal: bool,
    renewals: AtomicUsize,
    renewing: AtomicBool,
    lost_at: Mutex<Option<Instant>>,
    lose_after_preproof: Option<usize>,
    pause_postproof: Option<usize>,
    operation_timing: Option<Arc<OperationTiming>>,
    postproof_paused: Notify,
    resume_postproof: Notify,
}

impl Grants {
    fn new(parent: Sandbox) -> Self {
        Self {
            parent,
            row: Mutex::new(Row {
                member: String::new(),
                epoch: 0,
                write_fence: 7,
                expires_at: Instant::now(),
            }),
            admitted: Mutex::new(None),
            admission_reads: AtomicUsize::new(0),
            fail_epoch_read: false,
            fail_renewal: false,
            renewals: AtomicUsize::new(0),
            renewing: AtomicBool::new(false),
            lost_at: Mutex::new(None),
            lose_after_preproof: None,
            pause_postproof: None,
            operation_timing: None,
            postproof_paused: Notify::new(),
            resume_postproof: Notify::new(),
        }
    }

    fn row(&self) -> Row {
        self.row.lock().unwrap().clone()
    }

    /// Another member reserves the next epoch: the old grant is lost.
    fn lose(&self) {
        *self.lost_at.lock().unwrap() = Some(Instant::now());
        let mut row = self.row.lock().unwrap();
        *row = Row {
            member: "member-b".into(),
            epoch: row.epoch + 1,
            write_fence: row.write_fence,
            expires_at: Instant::now() + GRANT,
        };
    }

    fn live(&self, grant: &ReceiverGrant) -> Option<Instant> {
        let row = self.row.lock().unwrap();
        (row.member == grant.target.member
            && row.epoch == grant.target.epoch
            && row.write_fence == grant.write_fence
            && Instant::now() < row.expires_at)
            .then_some(row.expires_at)
    }

    fn operation_grant(&self, ctx: &OperationContext) -> Option<ReceiverGrant> {
        let admitted = self.admitted.lock().unwrap();
        let current = admitted.as_ref()?;
        let target = if ctx.lease.op_kind == MajorOpKind::ReviveSandbox {
            let QuiescenceTarget::RetainedRuntime {
                runtime_id,
                home_identity,
                ..
            } = &ctx.quiescence_target
            else {
                return None;
            };
            ReceiverTarget::revive_replacement(
                ctx,
                runtime_id.clone(),
                BOOT.into(),
                home_identity.clone(),
            )?
        } else {
            ReceiverTarget::allocated_operation(ctx, &TakeoverParent(&self.parent))?
        };
        current
            .renews_receiver_operation(ctx)
            .then(|| ReceiverGrant {
                target,
                write_fence: ctx.lease.op_fence,
                until: Instant::now() + Duration::from_secs(4),
            })
    }
}

#[async_trait::async_trait]
impl ReceiverGrantStore for Grants {
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let (sandbox, observed_epoch) = match request {
            CustodyRequest::Operation(ctx) => {
                if let Some(timing) = &self.operation_timing {
                    timing.round("committed grant", timing.store).await;
                }
                let mut result = self.operation_grant(ctx);
                if let Some(timing) = &self.operation_timing {
                    if let (Some(grant), Some(cap)) =
                        (&mut result, *timing.initial_grant_cap.lock().unwrap())
                    {
                        grant.until = grant.until.min(cap);
                    }
                }
                return Ok(result);
            }
            CustodyRequest::Active {
                sandbox,
                observed_epoch,
                ..
            } => (sandbox, observed_epoch),
        };
        let mut row = self.row.lock().unwrap();
        if row.epoch != observed_epoch {
            return Ok(None);
        }
        if Instant::now() >= row.expires_at {
            *row = Row {
                member: scope.member_instance_id.into(),
                epoch: observed_epoch + 1,
                write_fence: row.write_fence,
                expires_at: Instant::now() + GRANT,
            };
        } else if row.member != scope.member_instance_id {
            return Ok(None);
        }
        Ok(
            ReceiverTarget::active(&TakeoverParent(sandbox), &row.member, row.epoch).map(
                |target| ReceiverGrant {
                    target,
                    write_fence: row.write_fence,
                    until: row.expires_at,
                },
            ),
        )
    }

    async fn undispatched_create(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        Ok(None)
    }

    async fn active_receiver_epoch(&self, _: &Sandbox) -> Result<u64, SandboxStoreError> {
        if self.fail_epoch_read {
            return Err(SandboxStoreError::Unavailable(
                "fixture receiver epoch read failed".into(),
            ));
        }
        Ok(self.row.lock().unwrap().epoch)
    }

    async fn admitted_operation(
        &self,
        _: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.admission_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.admitted.lock().unwrap().clone())
    }

    async fn renew_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if let CustodyRequest::Operation(_) = request {
            return self.confirm_grant(scope, request, grant).await;
        }
        if self.fail_renewal {
            return Err(SandboxStoreError::Unavailable(
                "fixture receiver renewal failed".into(),
            ));
        }
        let renewal = self.renewals.fetch_add(1, Ordering::SeqCst) + 1;
        if self.live(grant).is_none() {
            return Ok(None);
        }
        let until = {
            let mut row = self.row.lock().unwrap();
            row.expires_at = Instant::now() + GRANT;
            row.expires_at
        };
        if self.lose_after_preproof == Some(renewal) {
            self.lose();
        }
        self.renewing.store(true, Ordering::SeqCst);
        Ok(Some(until))
    }

    async fn confirm_grant(
        &self,
        _: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if let CustodyRequest::Operation(ctx) = request {
            let mut grant_cap = None;
            if let Some(timing) = &self.operation_timing {
                timing.round("grant proof", timing.store).await;
                let post = timing
                    .rounds
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|round| round.0 == "confirm");
                if timing.refuse_postproof && post {
                    return Ok(None);
                }
                grant_cap = timing
                    .grant_cap
                    .lock()
                    .unwrap()
                    .filter(|(after_ack, _)| *after_ack == post)
                    .map(|(_, until)| until);
            }
            return Ok(self
                .operation_grant(ctx)
                .filter(|current| current.target == grant.target)
                .map(|current| current.until.min(grant_cap.unwrap_or(current.until))));
        }
        if self.renewing.swap(false, Ordering::SeqCst)
            && self.pause_postproof == Some(self.renewals.load(Ordering::SeqCst))
        {
            self.postproof_paused.notify_one();
            self.resume_postproof.notified().await;
        }
        Ok(self.live(grant))
    }
}

pub(super) fn active_parent() -> Sandbox {
    let mut parent = crate::store::agent_access_fixtures::sandbox("renewal");
    parent.status = SandboxStatus::Active;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "active-runtime".into(),
        runtime_version: "image".into(),
        boot_id: Some(BOOT.into()),
        provision_generation: Some(1),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(home::native_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent
}

pub(super) fn handle() -> RuntimeHandle {
    RuntimeHandle::new("active-runtime")
}

struct Harness {
    parent: Sandbox,
    grants: Arc<Grants>,
    port: ReceiverGatePort,
    custody: DurableSandboxReceiverCustody,
    buckets: [u16; 1],
}

impl Harness {
    fn new(grants: Grants) -> Self {
        Self::with_receiver(grants, |port| Arc::new(port.clone()))
    }

    /// A harness whose custody reaches the port through `receiver`.
    fn with_receiver(
        grants: Grants,
        receiver: impl FnOnce(&ReceiverGatePort) -> Arc<dyn SandboxEpochReceiver>,
    ) -> Self {
        let grants = Arc::new(grants);
        let parent = grants.parent.clone();
        let port = ReceiverGatePort::new(handle());
        let custody = DurableSandboxReceiverCustody::new(grants.clone(), receiver(&port));
        Self {
            buckets: [sandbox_shard_id(parent.id.as_str())],
            parent,
            grants,
            port,
            custody,
        }
    }

    fn scope<'a>(&'a self, member: &'a str) -> WorkScope<'a> {
        WorkScope {
            member_instance_id: member,
            protocol: PROTOCOL_VERSION,
            buckets: &self.buckets,
            placement_revision: 1,
        }
    }

    async fn confirm(&self, member: &str) -> RenewableSandboxReceiver {
        self.custody
            .confirm_renewable_workspace(&self.scope(member), &self.parent)
            .await
            .unwrap()
            .expect("the receiver is confirmed")
    }

    /// Run `duration` of owner-gated work on the runtime, renewing as the
    /// Workspace worker does.
    async fn send(
        &self,
        receiver: &RenewableSandboxReceiver,
        duration: Duration,
    ) -> Option<Result<(), layer3_adapter::AdapterError>> {
        let runtime = receiver.receiver().acknowledgement.owner.runtime.clone();
        let scope = self.scope("member-a");
        let (custody, scope_ref) = (&self.custody, &scope);
        receiver
            .receiver()
            .send_renewing(
                &handle(),
                self.port.effect(&runtime, "workspace", duration),
                move |previous| async move {
                    custody
                        .renew(scope_ref, receiver, previous)
                        .await
                        .expect("receiver renewal store call must succeed")
                },
            )
            .await
    }
}

/// Each effect's epoch, start, end and whether its reply was admitted.
pub(super) fn gate_effects(port: &ReceiverGatePort) -> Vec<(u64, Instant, Instant, bool)> {
    port.events()
        .into_iter()
        .filter_map(|event| match event {
            GateEvent::Effect {
                epoch,
                started,
                ended,
                replied,
                ..
            } => Some((epoch, started, ended, replied)),
            GateEvent::Confirmed { .. } => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn active_custody_reads_the_established_epoch_and_refuses_lost_grant_renewal() {
    let harness = Harness::new(Grants::new(active_parent()));
    let first = harness.confirm("member-a").await;
    assert_eq!(first.receiver().acknowledgement.owner.epoch, 1);
    let established = harness.grants.row();

    let confirmed = harness.confirm("member-a").await;
    assert_eq!(
        confirmed.receiver().acknowledgement.owner.epoch,
        established.epoch
    );
    assert_eq!(harness.grants.row(), established);

    harness.grants.lose();
    let successor = harness.grants.row();
    let events = harness.port.events().len();
    assert!(harness
        .custody
        .renew(
            &harness.scope("member-a"),
            &confirmed,
            confirmed.receiver().valid_until,
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(harness.grants.row(), successor);
    assert_eq!(harness.port.events().len(), events);
}

#[tokio::test(start_paused = true)]
async fn a_failed_active_epoch_read_propagates_before_reservation() {
    let harness = Harness::new(Grants {
        fail_epoch_read: true,
        ..Grants::new(active_parent())
    });
    let before = harness.grants.row();
    let result = harness
        .custody
        .confirm_renewable_workspace(&harness.scope("member-a"), &harness.parent)
        .await;
    assert!(matches!(
        result,
        Err(SandboxStoreError::Unavailable(reason)) if reason == "fixture receiver epoch read failed"
    ));
    assert_eq!(harness.grants.row(), before);
    assert!(harness.port.events().is_empty());
}

#[tokio::test(start_paused = true)]
#[should_panic(expected = "receiver renewal store call must succeed: Unavailable")]
async fn a_failed_renewal_store_call_cannot_be_counted_as_lost_custody() {
    let harness = Harness::new(Grants {
        fail_renewal: true,
        ..Grants::new(active_parent())
    });
    let receiver = harness.confirm("member-a").await;
    assert_eq!(receiver.receiver().acknowledgement.owner.epoch, 1);

    let reply = harness.send(&receiver, Duration::from_millis(450)).await;
    panic!("renewal fixture swallowed the store error: {reply:?}");
}

#[tokio::test(start_paused = true)]
async fn renewal_keeps_one_long_effect_owned_past_both_leases() {
    let harness = Harness::new(Grants::new(active_parent()));
    let receiver = harness.confirm("member-a").await;
    assert_eq!(receiver.receiver().acknowledgement.owner.epoch, 1);
    let started = Instant::now();

    let reply = harness.send(&receiver, Duration::from_millis(3_700)).await;

    assert!(matches!(reply, Some(Ok(()))), "{reply:?}");
    assert!(started.elapsed() >= Duration::from_millis(3_700));
    // Exactly one effect, replied under the original epoch.
    assert_eq!(gate_effects(&harness.port).len(), 1);
    assert_eq!(gate_effects(&harness.port)[0].0, 1);
    assert!(gate_effects(&harness.port)[0].3);
    // Every confirmation after the first refreshed the same owner and epoch.
    let confirmations: Vec<_> = harness
        .port
        .events()
        .into_iter()
        .filter_map(|event| match event {
            GateEvent::Confirmed {
                member,
                epoch,
                refresh,
                ..
            } => Some((member, epoch, refresh)),
            GateEvent::Effect { .. } => None,
        })
        .collect();
    assert!(confirmations.len() >= 10, "{confirmations:?}");
    assert_eq!(confirmations[0], ("member-a".into(), 1, false));
    assert!(confirmations[1..]
        .iter()
        .all(|confirmation| *confirmation == ("member-a".into(), 1, true)));
    // The durable grant kept its epoch and outlived its first 3 s horizon.
    let row = harness.grants.row();
    assert_eq!((row.member.as_str(), row.epoch), ("member-a", 1));
    assert!(row.expires_at > started + GRANT);
}

#[tokio::test(start_paused = true)]
async fn a_late_send_renews_at_once_from_the_acknowledged_lease() {
    // The confirmation was slow: only 250 ms of its lease remain at entry.
    // Renewal follows the acknowledged deadline, so it starts at once rather
    // than a third of a lease after the send began, when the lease is gone.
    let harness = Harness::new(Grants::new(active_parent()));
    let receiver = harness.confirm("member-a").await;
    tokio::time::sleep_until(receiver.receiver().valid_until - Duration::from_millis(250)).await;
    let entered = Instant::now();

    let reply = harness.send(&receiver, Duration::from_millis(1_500)).await;

    assert!(matches!(reply, Some(Ok(()))), "{reply:?}");
    let renewals: Vec<_> = harness
        .port
        .events()
        .into_iter()
        .filter_map(|event| match event {
            GateEvent::Confirmed {
                refresh: true, at, ..
            } => Some(at),
            _ => None,
        })
        .collect();
    assert_eq!(renewals.first(), Some(&entered), "{renewals:?}");
    assert_eq!(
        harness.grants.renewals.load(Ordering::SeqCst),
        renewals.len()
    );
    assert_eq!(harness.grants.row().epoch, 1);
    assert_eq!(gate_effects(&harness.port).len(), 1);
}

/// Holds the reply of the first confirmation after the port applied it, as a
/// slow acknowledgement does. Later calls pass straight through.
struct HeldReceiver {
    port: ReceiverGatePort,
    held: AtomicBool,
    release: Notify,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for HeldReceiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.port.challenge(handle, owner, _startup_receiver).await
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        let acknowledgement = self.port.confirm(handle, confirmation).await;
        if !self.held.swap(true, Ordering::SeqCst) {
            self.release.notified().await;
        }
        acknowledgement
    }
}

/// Run every task made runnable at the current instant, without letting
/// the paused clock advance.
async fn settle() {
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
}

/// Confirm with the initial acknowledgement held until `acknowledged`
/// after the challenge, then start a 300 ms Workspace effect at once.
/// Returns the challenge instant, the send task and the renewals it asked
/// for, as (instant, previous deadline) pairs.
async fn delayed_send(
    acknowledged: Duration,
) -> (
    Arc<Harness>,
    Instant,
    tokio::task::JoinHandle<Option<Result<(), layer3_adapter::AdapterError>>>,
    Arc<Mutex<Vec<(Instant, Instant)>>>,
) {
    let held = Arc::new(std::sync::OnceLock::<Arc<HeldReceiver>>::new());
    let harness = Arc::new(Harness::with_receiver(
        Grants::new(active_parent()),
        |port| {
            let receiver = Arc::new(HeldReceiver {
                port: port.clone(),
                held: AtomicBool::new(false),
                release: Notify::new(),
            });
            assert!(held.set(receiver.clone()).is_ok());
            receiver
        },
    ));
    let held = held.get().unwrap().clone();
    let challenged = Instant::now();
    let confirming = tokio::spawn({
        let harness = harness.clone();
        async move { harness.confirm("member-a").await }
    });
    settle().await;
    // The runtime applied the owner; the manager is still waiting for it.
    assert!(held.held.load(Ordering::SeqCst));
    assert!(!confirming.is_finished());
    assert_eq!(
        confirmations(&harness.port),
        [("member-a".to_owned(), 1, false)]
    );
    tokio::time::advance(acknowledged).await;
    settle().await;
    assert!(!confirming.is_finished());
    held.release.notify_one();
    let receiver = Arc::new(confirming.await.unwrap());
    assert_eq!(challenged.elapsed(), acknowledged);
    assert_eq!(receiver.receiver().valid_until, challenged + LEASE);

    let renewals = Arc::new(Mutex::new(Vec::new()));
    let send = tokio::spawn({
        let (harness, renewals) = (harness.clone(), renewals.clone());
        async move {
            let runtime = receiver.receiver().acknowledgement.owner.runtime.clone();
            let scope = harness.scope("member-a");
            let (custody, scope, renewable) = (&harness.custody, &scope, &*receiver);
            receiver
                .receiver()
                .send_renewing(
                    &handle(),
                    harness
                        .port
                        .effect(&runtime, "workspace", Duration::from_millis(300)),
                    |previous| {
                        renewals.lock().unwrap().push((Instant::now(), previous));
                        async move {
                            custody
                                .renew(scope, renewable, previous)
                                .await
                                .expect("receiver renewal store call must succeed")
                        }
                    },
                )
                .await
        }
    });
    // The runtime admits the effect and starts its 300 ms at the
    // acknowledgement instant, before the test moves the clock.
    settle().await;
    assert_eq!(harness.port.entered(), 1);
    (harness, challenged, send, renewals)
}

/// Each gate confirmation as (member, epoch, refresh). A refresh is applied
/// only for the identical owner: member, epoch, runtime identity and handle.
fn confirmations(port: &ReceiverGatePort) -> Vec<(String, u64, bool)> {
    port.events()
        .into_iter()
        .filter_map(|event| match event {
            GateEvent::Confirmed {
                member,
                epoch,
                refresh,
                ..
            } => Some((member, epoch, refresh)),
            GateEvent::Effect { .. } => None,
        })
        .collect()
}

fn assert_one_effect_on_the_original_grant(harness: &Harness) {
    let effects = gate_effects(&harness.port);
    assert_eq!(effects.len(), 1);
    assert_eq!((effects[0].0, effects[0].3), (1, true));
    let row = harness.grants.row();
    assert_eq!(
        (row.member.as_str(), row.epoch, row.write_fence),
        ("member-a", 1, 7)
    );
}

#[tokio::test(start_paused = true)]
async fn renewal_uses_original_lease_after_delayed_initial_confirmation() {
    let ms = Duration::from_millis;
    let original = vec![
        ("member-a".to_owned(), 1, false),
        ("member-a".to_owned(), 1, true),
    ];

    // Acknowledged at 200 ms: the first renewal is due at 333 ms, a third of
    // the lease after the challenge, not a third after the send began.
    let (harness, t0, send, renewals) = delayed_send(ms(200)).await;
    tokio::time::advance(ms(132)).await;
    settle().await;
    assert!(!send.is_finished());
    assert!(renewals.lock().unwrap().is_empty());
    tokio::time::advance(ms(1)).await;
    settle().await;
    assert_eq!(*renewals.lock().unwrap(), [(t0 + ms(333), t0 + LEASE)]);
    assert_eq!(confirmations(&harness.port), original);
    tokio::time::advance(ms(167)).await;
    settle().await;
    assert!(send.is_finished());
    assert!(matches!(send.await.unwrap(), Some(Ok(()))));
    assert_one_effect_on_the_original_grant(&harness);

    // Acknowledged at 750 ms: the renewal is already due when the send
    // starts, and keeps the reply owned past the original 1,000 ms lease.
    let (harness, t0, send, renewals) = delayed_send(ms(750)).await;
    settle().await;
    assert_eq!(*renewals.lock().unwrap(), [(t0 + ms(750), t0 + LEASE)]);
    assert_eq!(confirmations(&harness.port), original);
    tokio::time::advance(ms(250)).await;
    settle().await;
    assert!(!send.is_finished());
    tokio::time::advance(ms(50)).await;
    settle().await;
    assert!(send.is_finished());
    assert!(matches!(send.await.unwrap(), Some(Ok(()))));
    // The next renewal is due at 1,083 ms: exactly one was needed.
    assert_eq!(renewals.lock().unwrap().len(), 1);
    assert_one_effect_on_the_original_grant(&harness);
}

#[tokio::test(start_paused = true)]
async fn an_unrenewed_effect_is_abandoned_at_its_first_lease() {
    // Without renewal, cloning takes longer than the initial one-second lease.
    let harness = Harness::new(Grants::new(active_parent()));
    let receiver = harness.confirm("member-a").await;
    let runtime = receiver.receiver().acknowledgement.owner.runtime.clone();
    let started = Instant::now();
    let reply = receiver
        .receiver()
        .send(
            &handle(),
            harness
                .port
                .effect(&runtime, "workspace", Duration::from_millis(1_518)),
        )
        .await;
    assert!(reply.is_none());
    assert!(started.elapsed() <= LEASE);
    tokio::time::sleep(Duration::from_secs(1)).await;
    // The runtime finished the work but refused its reply as stale.
    assert_eq!(gate_effects(&harness.port).len(), 1);
    assert!(!gate_effects(&harness.port)[0].3);
}

#[tokio::test(start_paused = true)]
async fn a_renewal_loss_ends_the_attempt_before_an_early_reply() {
    // Control (a): the first renewal loses the grant after its preproof; the
    // runtime would reply Ok shortly after. The manager must not accept it.
    let mut grants = Grants::new(active_parent());
    grants.lose_after_preproof = Some(1);
    let harness = Harness::new(grants);
    let receiver = harness.confirm("member-a").await;
    let started = Instant::now();

    let reply = harness.send(&receiver, Duration::from_millis(450)).await;

    assert!(reply.is_none(), "{reply:?}");
    let ended = started.elapsed();
    assert!(ended < Duration::from_millis(450), "{ended:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    // The in-flight confirmation refreshed the runtime before the postproof
    // failed, so the runtime committed and replied; the manager refused it.
    assert_eq!(gate_effects(&harness.port).len(), 1);
    assert!(gate_effects(&harness.port)[0].3);
    assert_eq!(harness.grants.row().epoch, 2);
}

/// Control (b): a reply that arrives while the postproof is paused is held,
/// then accepted only if the postproof proves the same grant.
async fn reply_during_paused_postproof(
    lose: bool,
) -> Option<Result<(), layer3_adapter::AdapterError>> {
    let mut grants = Grants::new(active_parent());
    grants.pause_postproof = Some(1);
    let harness = Arc::new(Harness::new(grants));
    let receiver = Arc::new(harness.confirm("member-a").await);
    let send = tokio::spawn({
        let (harness, receiver) = (harness.clone(), receiver.clone());
        async move { harness.send(&receiver, Duration::from_millis(400)).await }
    });
    harness.grants.postproof_paused.notified().await;
    // The runtime replies Ok at 400 ms, while the postproof is paused.
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(gate_effects(&harness.port).len(), 1);
    assert!(gate_effects(&harness.port)[0].3);
    assert!(!send.is_finished());
    if lose {
        harness.grants.lose();
    }
    harness.grants.resume_postproof.notify_one();
    send.await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_reply_held_during_the_postproof_is_discarded_when_the_grant_is_lost() {
    assert!(reply_during_paused_postproof(true).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_reply_held_during_the_postproof_is_accepted_once_it_is_proved() {
    assert!(matches!(
        reply_during_paused_postproof(false).await,
        Some(Ok(()))
    ));
}

#[tokio::test(start_paused = true)]
async fn a_loss_between_preproof_and_acknowledgement_serializes_the_successor() {
    let mut grants = Grants::new(active_parent());
    grants.lose_after_preproof = Some(2);
    let harness = Arc::new(Harness::new(grants));
    let receiver = harness.confirm("member-a").await;
    let started = Instant::now();

    let reply = harness.send(&receiver, Duration::from_millis(3_500)).await;

    // The stale attempt ended at the loss, within one lease of it.
    assert!(reply.is_none());
    let lost_at = harness
        .grants
        .lost_at
        .lock()
        .unwrap()
        .expect("the grant was lost");
    assert!(lost_at.elapsed() < LEASE, "{:?}", lost_at.elapsed());
    // The successor confirms its own higher epoch and runs its effect.
    let successor = loop {
        match harness
            .custody
            .confirm_renewable_workspace(&harness.scope("member-b"), &harness.parent)
            .await
        {
            Ok(Some(successor)) => break successor,
            Ok(None) | Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    assert_eq!(
        successor.receiver().acknowledgement.owner.instance_id,
        "member-b"
    );
    assert!(successor.receiver().acknowledgement.owner.epoch > 1);
    let runtime = successor.receiver().acknowledgement.owner.runtime.clone();
    let successor_reply = successor
        .receiver()
        .send(
            &handle(),
            harness
                .port
                .effect(&runtime, "successor", Duration::from_millis(10)),
        )
        .await;
    assert!(matches!(successor_reply, Some(Ok(()))));

    let events = harness.port.events();
    let old_end = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Effect {
                label: "workspace",
                ended,
                replied,
                ..
            } => Some((*ended, *replied)),
            _ => None,
        })
        .unwrap();
    // The old effect ran to completion and its reply was refused.
    assert!(old_end.0 >= started + Duration::from_millis(3_500));
    assert!(!old_end.1);
    // The in-flight confirmation refreshed the old owner after the loss; the
    // successor's first ownership change waited for the old effect.
    assert!(events.iter().any(|event| matches!(
        event,
        GateEvent::Confirmed { member, epoch: 1, refresh: true, at }
            if member == "member-a" && *at >= lost_at
    )));
    let successor_confirmed = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Confirmed {
                member,
                refresh: false,
                at,
                ..
            } if member == "member-b" => Some(*at),
            _ => None,
        })
        .unwrap();
    assert!(successor_confirmed >= old_end.0);
    let successor_started = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Effect {
                label: "successor",
                started,
                ..
            } => Some(*started),
            _ => None,
        })
        .unwrap();
    assert!(successor_started >= old_end.0, "effects overlapped");
}

#[tokio::test(start_paused = true)]
async fn renewal_never_reserves_and_refuses_another_owner_or_deadline() {
    let harness = Harness::new(Grants::new(active_parent()));
    let receiver = harness.confirm("member-a").await;
    let scope = harness.scope("member-a");
    let previous = receiver.receiver().valid_until;
    assert!(harness
        .custody
        .renew(&scope, &receiver, previous)
        .await
        .unwrap()
        .is_some());
    // Another member, or a passed deadline, proves nothing.
    assert!(harness
        .custody
        .renew(&harness.scope("member-b"), &receiver, previous)
        .await
        .unwrap()
        .is_none());
    assert!(harness
        .custody
        .renew(&scope, &receiver, Instant::now())
        .await
        .unwrap()
        .is_none());
    // An expired grant is lost: renewal neither revives nor reserves it.
    tokio::time::advance(GRANT + LEASE).await;
    let expired = harness.grants.row();
    assert!(harness
        .custody
        .renew(&scope, &receiver, Instant::now() + LEASE)
        .await
        .unwrap()
        .is_none());
    assert_eq!(harness.grants.row(), expired);
    // A grant replaced by a higher epoch is lost the same way.
    let receiver = harness.confirm("member-a").await;
    harness.grants.lose();
    let replaced = harness.grants.row();
    assert!(harness
        .custody
        .renew(&scope, &receiver, receiver.receiver().valid_until)
        .await
        .unwrap()
        .is_none());
    assert_eq!(harness.grants.row(), replaced);
}

fn confirm_placement(router: &ShardRouter, sequence: u64, routing_generation: u64) {
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence,
                routing_generation,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: "member-a".into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://manager.invalid".into(),
                        expires_at_ms: 600_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 10,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(600),
            }),
            now,
        )
        .unwrap();
}

/// Run a 1.5 s effect under a receiver confirmed at the first placement,
/// while a membership update at 500 ms confirms `routing_generation`.
/// Returns the reply, when the send ended, and both placement revisions.
async fn send_across_placement(
    routing_generation: u64,
) -> (
    Option<Result<(), layer3_adapter::AdapterError>>,
    Duration,
    u64,
    u64,
) {
    let harness = Harness::new(Grants::new(active_parent()));
    let (router, routing) = DispatchRouting::standalone("member-a".into());
    confirm_placement(&router, 1, 1);
    let view = routing.snapshot(Instant::now()).unwrap();
    let receiver = harness
        .custody
        .confirm_renewable_workspace(&view.work_scope().unwrap(), &harness.parent)
        .await
        .unwrap()
        .unwrap();
    let runtime = receiver.receiver().acknowledgement.owner.runtime.clone();
    let started = Instant::now();
    let send = async {
        let reply = receiver
            .send_placed(
                &harness.custody as &dyn WorkspaceReceiverCustody,
                renew_workspace,
                &routing,
                &handle(),
                harness
                    .port
                    .effect(&runtime, "workspace", Duration::from_millis(1_500)),
            )
            .await;
        (reply, started.elapsed())
    };
    let membership = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        confirm_placement(&router, 2, routing_generation);
    };
    let ((reply, ended), ()) = tokio::join!(send, membership);
    let current = routing.snapshot(Instant::now()).unwrap();
    // The Sandbox's bucket is owned at both placements.
    assert!(takeover_scope_contains(
        &current.work_scope().unwrap(),
        sandbox_shard_id(harness.parent.id.as_str())
    ));
    (
        reply,
        ended,
        view.placement_revision(),
        current.placement_revision(),
    )
}

#[tokio::test(start_paused = true)]
async fn a_heartbeat_at_the_same_placement_revision_keeps_renewing() {
    // Control (a): a healthy heartbeat refreshes the lease, not the placement.
    let (reply, ended, first, current) = send_across_placement(1).await;
    assert_eq!(first, current);
    assert!(matches!(reply, Some(Ok(()))), "{reply:?}");
    assert!(ended >= Duration::from_millis(1_500));
}

#[tokio::test(start_paused = true)]
async fn a_bucket_lost_and_regained_at_a_newer_revision_ends_the_old_call() {
    // Control (b): a skipped routing generation hides a loss and regain of
    // the same buckets; its newer revision is not the receiver's placement.
    let (reply, ended, first, current) = send_across_placement(3).await;
    assert!(current > first);
    assert!(reply.is_none(), "{reply:?}");
    // The first renewal after the change ends the call, well before the
    // effect could reply or the acknowledged lease could pass.
    assert!(ended >= Duration::from_millis(500), "{ended:?}");
    assert!(
        ended < Duration::from_millis(500) + LEASE / 3 + Duration::from_millis(1),
        "{ended:?}"
    );
}

fn provisioning() -> (OperationContext, Sandbox) {
    let mut parent = active_parent();
    parent.status = SandboxStatus::Provisioning;
    let home = parent.lifecycle.home.as_ref().unwrap();
    let claim = home.native_pool.as_ref().unwrap().claim.as_ref().unwrap();
    let ctx = OperationContext {
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            claim: Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
            controller: None,
        },
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "create".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "member-a".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 1,
        attempt: 0,
    };
    let binding = parent.runtime.as_mut().unwrap();
    binding.runtime_id = "active-runtime".into();
    binding.runtime_version = claim.request.pool.spec.image.uri.clone();
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    (ctx, parent)
}

#[tokio::test(start_paused = true)]
async fn provisioning_renewal_proves_the_same_create_operation_and_epoch() {
    let (ctx, parent) = provisioning();
    let grants = Grants::new(parent);
    *grants.admitted.lock().unwrap() = Some(ctx.clone());
    let harness = Harness::new(grants);
    let receiver = harness.confirm("member-a").await;
    assert_eq!(receiver.receiver().acknowledgement.owner.epoch, 2);
    let scope = harness.scope("member-a");
    let renewed = harness
        .custody
        .renew(&scope, &receiver, receiver.receiver().valid_until)
        .await
        .unwrap()
        .expect("the same Create operation renews its receiver");
    // The operation's own worker renewed its lease: still the same operation.
    let mut extended = ctx.clone();
    extended.lease.lease_until_ms += 30_000;
    *harness.grants.admitted.lock().unwrap() = Some(extended.clone());
    assert!(harness
        .custody
        .renew(&scope, &receiver, renewed)
        .await
        .unwrap()
        .is_some());
    assert_eq!(harness.grants.admission_reads.load(Ordering::SeqCst), 1);
    let mut replacement = extended.clone();
    replacement.lease.op_id.push_str("-new");
    *harness.grants.admitted.lock().unwrap() = Some(replacement);
    assert!(harness
        .custody
        .renew(&scope, &receiver, renewed)
        .await
        .unwrap()
        .is_none());
    // A changed owner epoch is not the pinned operation's receiver.
    let mut successor = extended;
    successor.owner_epoch = 3;
    *harness.grants.admitted.lock().unwrap() = Some(successor);
    assert!(harness
        .custody
        .renew(&scope, &receiver, renewed)
        .await
        .unwrap()
        .is_none());
}

struct OperationTiming {
    store: Duration,
    wire: Duration,
    binding_postproof: Duration,
    refuse_postproof: bool,
    grant_cap: Mutex<Option<(bool, Instant)>>,
    initial_grant_cap: Mutex<Option<Instant>>,
    next_offer_ms: Mutex<Option<u64>>,
    challenge_entered: tokio::sync::Notify,
    rounds: Mutex<Vec<(&'static str, u128)>>,
}

impl OperationTiming {
    async fn round(&self, name: &'static str, latency: Duration) {
        let start = Instant::now();
        if !latency.is_zero() {
            tokio::time::sleep(latency).await;
        }
        self.rounds
            .lock()
            .unwrap()
            .push((name, start.elapsed().as_millis()));
    }
}

struct TimedOperationReceiver {
    port: ReceiverGatePort,
    timing: Arc<OperationTiming>,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for TimedOperationReceiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.timing.challenge_entered.notify_one();
        self.timing.round("challenge", self.timing.wire).await;
        let mut challenge = self
            .port
            .challenge(handle, owner, _startup_receiver)
            .await?;
        if let Some(advertised_ms) = self.timing.next_offer_ms.lock().unwrap().take() {
            challenge.valid_for_ms = advertised_ms;
        }
        Ok(challenge)
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.timing.round("confirm", self.timing.wire).await;
        let ack = self.port.confirm(handle, confirmation).await?;
        if !self.timing.binding_postproof.is_zero() {
            self.timing
                .round("Pod postproof", self.timing.binding_postproof)
                .await;
        }
        Ok(ack)
    }
}

fn timed_revive(
    store_ms: u64,
    refuse_postproof: bool,
    binding_postproof_ms: u64,
) -> (Harness, OperationContext, Arc<OperationTiming>) {
    timed_revive_with_offer(store_ms, refuse_postproof, binding_postproof_ms, 80, false)
}

fn timed_revive_with_offer(
    store_ms: u64,
    refuse_postproof: bool,
    binding_postproof_ms: u64,
    wire_ms: u64,
    startup_offers: bool,
) -> (Harness, OperationContext, Arc<OperationTiming>) {
    let timing = Arc::new(OperationTiming {
        store: Duration::from_millis(store_ms),
        wire: Duration::from_millis(wire_ms),
        binding_postproof: Duration::from_millis(binding_postproof_ms),
        refuse_postproof,
        grant_cap: Mutex::default(),
        initial_grant_cap: Mutex::default(),
        next_offer_ms: Mutex::default(),
        challenge_entered: tokio::sync::Notify::new(),
        rounds: Mutex::default(),
    });
    let parent = active_parent();
    let home_identity = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let ctx = OperationContext {
        resource: OperationResource::Sandbox,
        sandbox_id: parent.id.clone(),
        lease: ActiveOpLease::successor(
            None,
            "revive-renewal".into(),
            MajorOpKind::ReviveSandbox,
            "member-a".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: handle().0,
            boot_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            home_identity,
        },
    };
    let mut grants = Grants::new(parent);
    grants.operation_timing = Some(timing.clone());
    *grants.admitted.get_mut().unwrap() = Some(ctx.clone());
    let harness = Harness::with_receiver(grants, |port| {
        Arc::new(TimedOperationReceiver {
            port: port.clone().with_startup_offers(startup_offers),
            timing: timing.clone(),
        })
    });
    (harness, ctx, timing)
}

async fn confirm_timed_revive(
    harness: &Harness,
    ctx: &OperationContext,
) -> ConfirmedSandboxReceiver {
    let owner = harness.grants.operation_grant(ctx).unwrap().target.owner();
    let challenged_at = Instant::now();
    let challenge = harness
        .port
        .challenge(&handle(), &owner, false)
        .await
        .unwrap();
    let acknowledgement = harness
        .port
        .confirm(
            &handle(),
            &SandboxOwnerConfirmation {
                owner,
                nonce: challenge.nonce,
            },
        )
        .await
        .unwrap();
    ConfirmedSandboxReceiver {
        handle: handle(),
        acknowledgement,
        valid_until: challenged_at + LEASE,
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    }
}

#[tokio::test(start_paused = true)]
async fn operation_renewal_fits_two_proofs_and_two_runtime_exchanges() {
    for (store_ms, pinned) in [(100_u64, false), (100, true), (190, false), (190, true)] {
        let (harness, ctx, timing) = timed_revive(store_ms, false, 0);
        let scope = harness.scope("member-a");
        let receiver = confirm_timed_revive(&harness, &ctx).await;
        let due = renewal_due(receiver.valid_until, SandboxReceiverLease::Standard);
        tokio::time::sleep_until(due).await;
        let previous = receiver.valid_until;
        assert_eq!((previous - due).as_millis(), 667);
        let result = if pinned {
            harness
                .custody
                .renew_operation(&scope, &ctx, &receiver, previous)
                .await
                .unwrap()
        } else {
            // The old renewal called the general acquisition with the old lease
            // as its enclosing send deadline.
            tokio::time::timeout_at(previous, harness.custody.confirm_operation(&scope, &ctx))
                .await
                .ok()
                .and_then(|result| match result.unwrap() {
                    Some(SandboxOperationAuthority::Receiver(renewed)) => Some(renewed.valid_until),
                    _ => None,
                })
        };
        let elapsed = due.elapsed().as_millis();
        let mut rounds = vec![
            ("grant proof", u128::from(store_ms)),
            ("challenge", 80),
            ("confirm", 80),
            ("grant proof", u128::from(store_ms)),
        ];
        if !pinned {
            rounds.insert(0, ("committed grant", u128::from(store_ms)));
            rounds.swap(1, 2);
        }
        let total = rounds.iter().map(|round| round.1).sum::<u128>();
        let success = total < 667;
        assert_eq!(result.is_some(), success);
        assert_eq!(elapsed, total.min(667));
        if !success {
            assert_eq!(rounds.pop().unwrap().0, "grant proof");
        }
        assert_eq!(*timing.rounds.lock().unwrap(), rounds);
        println!("receiver renewal pinned={pinned} elapsed={elapsed}ms completed={success} legs={rounds:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn pinned_operation_renewal_refuses_a_changed_grant_before_or_after_confirmation() {
    let (harness, ctx, timing) = timed_revive(100, true, 0);
    let scope = harness.scope("member-a");
    let mut receiver = confirm_timed_revive(&harness, &ctx).await;
    let previous = receiver.valid_until;
    tokio::time::sleep_until(renewal_due(previous, SandboxReceiverLease::Standard)).await;

    // Same-epoch owner with another boot is not the committed target.
    let original_boot = std::mem::replace(
        &mut receiver.acknowledgement.owner.runtime.boot_id,
        "dddddddddddddddddddddddddddddddd".into(),
    );
    assert!(harness
        .custody
        .renew_operation(&scope, &ctx, &receiver, previous)
        .await
        .unwrap()
        .is_none());
    assert_eq!(*timing.rounds.lock().unwrap(), [("grant proof", 100)]);
    receiver.acknowledgement.owner.runtime.boot_id = original_boot;

    // The equivalent of a grant lost after the runtime acknowledged it.
    timing.rounds.lock().unwrap().clear();
    assert!(harness
        .custody
        .renew_operation(&scope, &ctx, &receiver, previous)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        *timing.rounds.lock().unwrap(),
        [
            ("grant proof", 100),
            ("challenge", 80),
            ("confirm", 80),
            ("grant proof", 100)
        ]
    );
    assert_eq!(
        confirmations(&harness.port),
        [("member-a".into(), 3, false), ("member-a".into(), 3, true)]
    );
}

#[tokio::test(start_paused = true)]
async fn pinned_startup_renewal_stops_before_challenge_when_grant_is_short() {
    let (harness, ctx, timing) = timed_revive_with_offer(12, false, 0, 80, true);
    let scope = harness.scope("member-a");
    let Some(SandboxOperationAuthority::Receiver(receiver)) = harness
        .custody
        .confirm_operation(&scope, &ctx)
        .await
        .unwrap()
    else {
        panic!("a live grant covers the initial startup offer");
    };
    assert_eq!(receiver.lease, SandboxReceiverLease::Startup);
    let due = renewal_due(receiver.valid_until, receiver.lease);
    tokio::time::sleep_until(due).await;
    timing.rounds.lock().unwrap().clear();
    *timing.grant_cap.lock().unwrap() = Some((false, due + Duration::from_millis(4_011)));

    let renewed = harness
        .custody
        .renew_operation(&scope, &ctx, &receiver, receiver.valid_until)
        .await
        .unwrap();
    assert!(renewed.is_none());
    assert_eq!(*timing.rounds.lock().unwrap(), [("grant proof", 12)]);
}

#[tokio::test(start_paused = true)]
async fn changed_startup_offer_ends_the_attempt_and_discards_the_held_reply() {
    let (harness, ctx, timing) = timed_revive_with_offer(12, false, 0, 160, true);
    let scope = harness.scope("member-a");
    let Some(SandboxOperationAuthority::Receiver(receiver)) = harness
        .custody
        .confirm_operation(&scope, &ctx)
        .await
        .unwrap()
    else {
        panic!("a live grant covers the startup offer");
    };
    assert_eq!(receiver.lease, SandboxReceiverLease::Startup);
    *timing.next_offer_ms.lock().unwrap() = Some(SANDBOX_RECEIVER_LEASE_MS);
    timing.rounds.lock().unwrap().clear();
    let reply_at = renewal_due(receiver.valid_until, receiver.lease) + Duration::from_millis(80);
    let reply_arrived = AtomicBool::new(false);
    let renewal_attempts = AtomicUsize::new(0);
    let (custody, scope, ctx, receiver_ref) = (&harness.custody, &scope, &ctx, &receiver);
    let result = receiver
        .send_renewing(
            &handle(),
            async {
                tokio::time::sleep_until(reply_at).await;
                reply_arrived.store(true, Ordering::SeqCst);
            },
            |previous| {
                renewal_attempts.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert!(matches!(
                        custody
                            .renew_operation(scope, ctx, receiver_ref, previous)
                            .await,
                        Err(SandboxStoreError::Conflict)
                    ));
                    None
                }
            },
        )
        .await;
    assert!(reply_arrived.load(Ordering::SeqCst));
    assert!(result.is_none());
    assert_eq!(renewal_attempts.load(Ordering::SeqCst), 1);
    assert_eq!(
        *timing.rounds.lock().unwrap(),
        [("grant proof", 12), ("challenge", 160)],
    );
}

#[tokio::test(start_paused = true)]
async fn renewal_rejects_a_grant_between_the_local_and_remote_expiry_bounds() {
    for after_ack in [false, true] {
        let (harness, ctx, timing) = timed_revive(12, false, 0);
        let scope = harness.scope("member-a");
        let receiver = confirm_timed_revive(&harness, &ctx).await;
        let previous = receiver.valid_until;
        let due = renewal_due(previous, SandboxReceiverLease::Standard);
        tokio::time::sleep_until(due).await;
        // Challenge starts 12 ms after renewal starts and its reply arrives 80 ms later.
        *timing.grant_cap.lock().unwrap() = Some((after_ack, due + Duration::from_millis(1_052)));
        assert!(harness
            .custody
            .renew_operation(&scope, &ctx, &receiver, previous)
            .await
            .unwrap()
            .is_none());
        let mut expected = vec![("grant proof", 12), ("challenge", 80)];
        if after_ack {
            expected.extend([("confirm", 80), ("grant proof", 12)]);
        }
        assert_eq!(*timing.rounds.lock().unwrap(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn operation_keeps_a_held_reply_through_two_renewals_at_regional_latency() {
    let (harness, ctx, _) = timed_revive(12, false, 80);
    let scope = harness.scope("member-a");
    let receiver = confirm_timed_revive(&harness, &ctx).await;
    let runtime = receiver.acknowledgement.owner.runtime.clone();
    let handle = handle();
    let initial = receiver.valid_until - LEASE;
    let reply_at = initial + Duration::from_millis(800);
    let effect_duration = reply_at - Instant::now();
    let observations = Mutex::new(Vec::new());
    let observations_ref = &observations;
    let (scope_ref, custody, receiver_ref, ctx_ref) = (&scope, &harness.custody, &receiver, &ctx);
    let reply = receiver
        .send_renewing(
            &handle,
            harness.port.effect(&runtime, "reopen", effect_duration),
            |previous| async move {
                let started = Instant::now();
                let renewed = custody
                    .renew_operation(scope_ref, ctx_ref, receiver_ref, previous)
                    .await
                    .unwrap();
                observations_ref.lock().unwrap().push((
                    started,
                    started.elapsed(),
                    previous,
                    renewed,
                ));
                renewed
            },
        )
        .await;
    assert!(matches!(reply, Some(Ok(()))));
    let observations = observations.into_inner().unwrap();
    assert_eq!(observations.len(), 2);
    for (started, elapsed, old, new) in &observations {
        assert_eq!(*started, renewal_due(*old, SandboxReceiverLease::Standard));
        assert_eq!(*elapsed, Duration::from_millis(264));
        let new = new.unwrap();
        assert_eq!(new, *started + Duration::from_millis(12) + LEASE);
        assert!(new > *old && *started + *elapsed < *old);
    }
    let effects = gate_effects(&harness.port);
    assert_eq!(effects.len(), 1);
    assert!(effects[0].3);
    assert_eq!(effects[0].2, reply_at);
    assert!(observations[1].0 < effects[0].2);
    assert_eq!(Instant::now(), observations[1].0 + observations[1].1);
    println!(
        "two renewals took 264 ms each at 80 ms runtime and Pod delay, one reply held to postproof"
    );
}

#[tokio::test(start_paused = true)]
async fn revive_acquisition_cannot_use_a_grant_refreshed_after_challenge_start() {
    for (grant_margin_ms, refresh_at_start_plus_one) in [(1, false), (0, false), (0, true)] {
        let (harness, ctx, timing) = timed_revive(0, false, 0);
        let scope = harness.scope("member-a");
        let challenge_start = Instant::now();
        let remote_bound = challenge_start + timing.wire + LEASE;
        *timing.initial_grant_cap.lock().unwrap() =
            Some(remote_bound + Duration::from_millis(grant_margin_ms));
        let confirm = harness.custody.confirm_operation(&scope, &ctx);
        let refresh = async {
            timing.challenge_entered.notified().await;
            assert_eq!(Instant::now(), challenge_start);
            if refresh_at_start_plus_one {
                tokio::time::sleep(Duration::from_millis(1)).await;
                assert_eq!(Instant::now(), challenge_start + Duration::from_millis(1));
                // The challenge's reply will arrive 79 ms after this refresh.
                *timing.initial_grant_cap.lock().unwrap() = None;
            }
        };
        let (result, ()) = tokio::join!(confirm, refresh);
        let accepted = grant_margin_ms > 0;
        assert_eq!(result.unwrap().is_some(), accepted);
        assert_eq!(confirmations(&harness.port).len(), usize::from(accepted));
    }
}

#[tokio::test(start_paused = true)]
async fn startup_negotiation_uses_the_actual_offer_and_retains_it_for_renewal() {
    let (harness, mut ctx, _) = timed_revive_with_offer(0, false, 160, 160, true);
    ctx.lease.lease_until_ms = 8_000;
    ctx.lease.deadline_at_ms = 8_000;
    *harness.grants.admitted.lock().unwrap() = Some(ctx.clone());
    let scope = harness.scope("member-a");
    let started = Instant::now();
    let Some(SandboxOperationAuthority::Receiver(receiver)) = harness
        .custody
        .confirm_operation(&scope, &ctx)
        .await
        .unwrap()
    else {
        panic!("the opted-in startup receiver should qualify");
    };
    assert_eq!(receiver.lease, SandboxReceiverLease::Startup);
    assert_eq!(receiver.valid_until, started + Duration::from_secs(3));

    let starts = Mutex::new(Vec::new());
    let starts = &starts;
    let custody = &harness.custody;
    let scope = &scope;
    let ctx = &ctx;
    let receiver_ref = &receiver;
    let reply_at = started + Duration::from_millis(2_300);
    let reply = receiver
        .send_renewing(
            &handle(),
            harness.port.effect(
                &receiver.acknowledgement.owner.runtime,
                "startup reopen",
                reply_at - Instant::now(),
            ),
            |previous| async move {
                starts.lock().unwrap().push(Instant::now());
                custody
                    .renew_operation(scope, ctx, receiver_ref, previous)
                    .await
                    .unwrap()
            },
        )
        .await;
    assert_eq!(reply, Some(Ok(())));
    assert_eq!(
        *starts.lock().unwrap(),
        [
            started + Duration::from_secs(1),
            started + Duration::from_secs(2),
        ],
    );
    assert_eq!(gate_effects(&harness.port).len(), 1);
    assert!(Instant::now() > reply_at);
}

#[tokio::test(start_paused = true)]
async fn startup_negotiation_accepts_an_old_runtime_offer() {
    let (harness, ctx, _) = timed_revive(0, false, 0);
    let scope = harness.scope("member-a");
    let started = Instant::now();
    let Some(SandboxOperationAuthority::Receiver(receiver)) = harness
        .custody
        .confirm_operation(&scope, &ctx)
        .await
        .unwrap()
    else {
        panic!("an old runtime's standard offer remains available");
    };
    assert_eq!(receiver.lease, SandboxReceiverLease::Standard);
    assert_eq!(receiver.valid_until, started + Duration::from_secs(1));
}
