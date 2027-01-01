//! Test port of the runtime's Sandbox owner gate (`layer4-runtime`
//! `manager_ownership`: `issue_challenge`, `confirm_owner`, `OwnerSession::
//! permit`, and `link::ownership::dispatch`). The control plane cannot link
//! the runtime, so manager tests drive this port. Each rule below names the
//! runtime code it follows, and the runtime's own tests
//! `same_epoch_renewal_is_not_blocked_by_a_long_running_control_effect` and
//! `takeover_waits_for_effect_in_progress_and_rechecks_queued_input` prove
//! those rules against the real gate.
use super::SandboxEpochReceiver;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS, SANDBOX_STARTUP_RECEIVER_LEASE_MS,
    },
    wire::v4::RuntimeIdentity,
    AdapterError, RuntimeHandle,
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::time::Instant;

/// One gate event, in the order the runtime applied it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GateEvent {
    /// `confirm_owner` installed or refreshed `epoch` of `member`.
    Confirmed {
        member: String,
        epoch: u64,
        refresh: bool,
        at: Instant,
    },
    /// An effect started under `epoch` and released its permit at `ended`.
    Effect {
        label: &'static str,
        epoch: u64,
        started: Instant,
        ended: Instant,
        replied: bool,
    },
}

#[derive(Default)]
struct Gate {
    owner: Option<SandboxTransportOwner>,
    deadline: Option<Instant>,
    challenges: BTreeMap<String, (SandboxTransportOwner, Instant)>,
    next_nonce: u64,
}

impl Gate {
    /// `admissible`: never an older epoch, or another owner at the same one.
    fn admissible(&self, owner: &SandboxTransportOwner) -> bool {
        !self.owner.as_ref().is_some_and(|previous| {
            previous.epoch > owner.epoch || previous.epoch == owner.epoch && previous != owner
        })
    }

    /// `OwnerSession::permit`: the exact owner with an unexpired lease.
    fn current(&self, owner: &SandboxTransportOwner) -> bool {
        self.owner.as_ref() == Some(owner)
            && self.deadline.is_some_and(|until| until > Instant::now())
    }
}

#[derive(Clone)]
pub(crate) struct ReceiverGatePort {
    handle: RuntimeHandle,
    gate: Arc<tokio::sync::Mutex<Gate>>,
    effects: Arc<tokio::sync::RwLock<()>>,
    entered: Arc<AtomicUsize>,
    startup_offers: bool,
    events: Arc<std::sync::Mutex<Vec<GateEvent>>>,
}

impl ReceiverGatePort {
    pub(crate) fn new(handle: RuntimeHandle) -> Self {
        Self {
            handle,
            gate: Default::default(),
            effects: Default::default(),
            entered: Default::default(),
            startup_offers: false,
            events: Default::default(),
        }
    }

    pub(crate) fn with_startup_offers(mut self, startup_offers: bool) -> Self {
        self.startup_offers = startup_offers;
        self
    }

    pub(crate) fn events(&self) -> Vec<GateEvent> {
        self.events.lock().unwrap().clone()
    }

    /// How many effects were admitted and started running.
    pub(crate) fn entered(&self) -> usize {
        self.entered.load(Ordering::SeqCst)
    }

    /// Run one owner-gated effect for `duration` as `link::ownership::
    /// dispatch` does: under a read permit of the presented owner, rechecked
    /// after the effect. The effect runs in the runtime, so a client that stops
    /// waiting does not cancel it.
    pub(crate) async fn effect(
        &self,
        runtime: &RuntimeIdentity,
        label: &'static str,
        duration: Duration,
    ) -> Result<(), AdapterError> {
        let owner = layer3_adapter::hosted::matching_sandbox_owner(&self.handle, runtime)?
            .ok_or(AdapterError::AccessRevoked)?;
        let port = self.clone();
        tokio::spawn(async move {
            let permit = port.effects.clone().read_owned().await;
            if !port.gate.lock().await.current(&owner) {
                return Err(stale());
            }
            port.entered.fetch_add(1, Ordering::SeqCst);
            let started = Instant::now();
            tokio::time::sleep(duration).await;
            let ended = Instant::now();
            drop(permit);
            let _recheck = port.effects.clone().read_owned().await;
            let replied = port.gate.lock().await.current(&owner);
            port.events.lock().unwrap().push(GateEvent::Effect {
                label,
                epoch: owner.epoch,
                started,
                ended,
                replied,
            });
            replied.then_some(()).ok_or_else(stale)
        })
        .await
        .expect("runtime effect task")
    }
}

fn stale() -> AdapterError {
    AdapterError::Rejected("manager_ownership_stale".into())
}

fn refused() -> SandboxStoreError {
    SandboxStoreError::Unavailable("manager_ownership_stale".into())
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for ReceiverGatePort {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        // `issue_challenge`.
        assert_eq!(handle, &self.handle);
        let mut gate = self.gate.lock().await;
        if !gate.admissible(owner) {
            return Err(refused());
        }
        gate.challenges
            .retain(|_, (_, deadline)| *deadline > Instant::now());
        gate.next_nonce += 1;
        let nonce = format!("nonce-{}", gate.next_nonce);
        let valid_for_ms = if self.startup_offers && startup_receiver {
            SANDBOX_STARTUP_RECEIVER_LEASE_MS
        } else {
            SANDBOX_RECEIVER_LEASE_MS
        };
        let deadline = Instant::now() + Duration::from_millis(valid_for_ms);
        gate.challenges
            .insert(nonce.clone(), (owner.clone(), deadline));
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce,
            valid_for_ms,
        })
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        // `confirm_owner`: a refresh of the identical owner proceeds during an
        // authorized effect; any other owner waits for every prior effect.
        assert_eq!(handle, &self.handle);
        let owner = &confirmation.owner;
        let refresh = {
            let gate = self.gate.lock().await;
            gate.owner.as_ref() == Some(owner) && gate.deadline.is_some()
        };
        let _exclusive = if refresh {
            None
        } else {
            Some(self.effects.clone().write_owned().await)
        };
        let mut gate = self.gate.lock().await;
        let (challenged, deadline) = gate
            .challenges
            .remove(&confirmation.nonce)
            .ok_or_else(refused)?;
        if &challenged != owner || deadline <= Instant::now() || !gate.admissible(owner) {
            return Err(refused());
        }
        gate.owner = Some(owner.clone());
        gate.deadline = Some(match gate.deadline {
            Some(until) if refresh => until.max(deadline),
            _ => deadline,
        });
        self.events.lock().unwrap().push(GateEvent::Confirmed {
            member: owner.instance_id.clone(),
            epoch: owner.epoch,
            refresh,
            at: Instant::now(),
        });
        Ok(SandboxOwnerAcknowledgement {
            owner: owner.clone(),
        })
    }
}
