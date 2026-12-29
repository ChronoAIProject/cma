//! Local qualification checkpoints selected by immutable operation digests.

use layer2_core::{
    agent_ownership::{
        qualification_owner_digest, CapturedOwner, OwnershipError, OwnershipToken, Settlement,
    },
    qualification::{ControlCheckpoint, ControlContext, ControlOperation, ControlSchedule},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::oneshot,
    time::{timeout_at, Instant},
};

use crate::{
    lifecycle_evidence::{Digest, SelectedObservation},
    scope::{QualificationCheckpoint, QualificationObservation, QualificationScope},
};

#[path = "renewal.rs"]
mod renewal;
pub use renewal::{RenewalArm, RenewalEvidence, RenewalOutcome};
#[path = "revoke.rs"]
mod revoke;
pub use revoke::{RevokeArm, RevokeCase};

#[cfg(unix)]
#[path = "transport.rs"]
pub mod transport;

pub(crate) const MAX_ARMS: usize = 32;
const MAX_LIFETIME: Duration = Duration::from_secs(30);

#[derive(Clone, Default)]
pub struct Registry {
    entries: Arc<Mutex<HashMap<ControlContext, Entry>>>,
    renewal: Arc<Mutex<Option<renewal::Entry>>>,
    revoke: Arc<Mutex<std::sync::Weak<revoke::Entry>>>,
}

struct Entry {
    generation: Arc<()>,
    expires_at: Instant,
    checkpoint: Option<Checkpoint>,
    binding: Option<CaptureBinding>,
}

struct Checkpoint {
    reached: oneshot::Sender<ControlArrival>,
    release: oneshot::Receiver<()>,
}

enum ControlArrival {
    Schedule {
        schedule: ControlSchedule,
        observation: Option<SelectedObservation>,
    },
    Handoff(SelectedObservation),
}

#[derive(Clone)]
pub(crate) struct CaptureBinding {
    pub(crate) scope: QualificationScope,
    pub(crate) plan_digest: Digest,
    pub(crate) checkpoint: QualificationCheckpoint,
    pub(crate) owner_digest: Option<[u8; 32]>,
}

impl CaptureBinding {
    fn record(&self, observation: QualificationObservation) -> SelectedObservation {
        SelectedObservation::capture(self.plan_digest, &observation)
    }
}

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum ArmError {
    #[error("checkpoint lifetime is out of bounds")]
    InvalidLifetime,
    #[error("a checkpoint for this request is already armed")]
    AlreadyArmed,
    #[error("qualification checkpoint capacity reached")]
    AtCapacity,
    #[error("captured authority belongs to a different Agent")]
    WrongAgent,
}

impl Registry {
    pub fn arm(
        &self,
        context: ControlContext,
        lifetime: Duration,
    ) -> Result<ArmedControl, ArmError> {
        self.arm_control(context, lifetime, None, None)
    }

    pub(crate) fn arm_control(
        &self,
        context: ControlContext,
        lifetime: Duration,
        captured_owner: Option<CapturedOwner>,
        binding: Option<CaptureBinding>,
    ) -> Result<ArmedControl, ArmError> {
        if captured_owner
            .as_ref()
            .is_some_and(|owner| context.agent_digest() != owner.agent_digest())
        {
            return Err(ArmError::WrongAgent);
        }
        if lifetime.is_zero() || lifetime > MAX_LIFETIME {
            return Err(ArmError::InvalidLifetime);
        }
        let now = Instant::now();
        let expires_at = now + lifetime;
        let mut entries = self.entries.lock().expect("checkpoint registry lock");
        entries.retain(|_, entry| entry.expires_at > now);
        if entries.contains_key(&context) {
            return Err(ArmError::AlreadyArmed);
        }
        if entries.len() >= MAX_ARMS {
            return Err(ArmError::AtCapacity);
        }
        let (on_reach, reached) = oneshot::channel();
        let (release, on_release) = oneshot::channel();
        let generation = Arc::new(());
        entries.insert(
            context,
            Entry {
                generation: generation.clone(),
                expires_at,
                checkpoint: Some(Checkpoint {
                    reached: on_reach,
                    release: on_release,
                }),
                binding,
            },
        );
        Ok(ArmedControl {
            registration: Registration {
                registry: self.clone(),
                context,
                generation,
            },
            reached: Some(reached),
            captured_owner,
            release,
            expires_at,
        })
    }

    pub fn arm_with_owner(
        &self,
        context: ControlContext,
        lifetime: Duration,
        owner: CapturedOwner,
    ) -> Result<ArmedControl, ArmError> {
        self.arm_control(context, lifetime, Some(owner), None)
    }

    fn take_checkpoint<T>(
        &self,
        context: ControlContext,
        capture: impl FnOnce(Option<&CaptureBinding>) -> Option<T>,
    ) -> Option<(Checkpoint, Registration, Instant, T)> {
        let mut entries = self.entries.lock().expect("checkpoint registry lock");
        let entry = entries.get_mut(&context)?;
        if Instant::now() >= entry.expires_at {
            entries.remove(&context);
            return None;
        }
        let checkpoint = entry.checkpoint.as_ref()?;
        if checkpoint.reached.is_closed() {
            return None;
        }
        let data = capture(entry.binding.as_ref())?;
        Some((
            entry.checkpoint.take()?,
            Registration {
                registry: self.clone(),
                context,
                generation: entry.generation.clone(),
            },
            entry.expires_at,
            data,
        ))
    }

    async fn reach(
        &self,
        context: ControlContext,
        schedule: ControlSchedule,
        operation: Option<ControlOperation>,
        owner: Option<&OwnershipToken>,
    ) {
        let Some((checkpoint, _registration, expires_at, observation)) =
            self.take_checkpoint(context, |binding| {
                let Some(binding) = binding else {
                    return Some(None);
                };
                if !matches!(binding.checkpoint, QualificationCheckpoint::Control(_)) {
                    return None;
                }
                if operation.is_some_and(|operation| {
                    binding.checkpoint != QualificationCheckpoint::Control(operation)
                }) {
                    return None;
                }
                Some(operation.and_then(|operation| {
                    if binding
                        .owner_digest
                        .is_some_and(|digest| owner.map(qualification_owner_digest) != Some(digest))
                    {
                        return None;
                    }
                    binding
                        .scope
                        .observe_schedule(operation, context, schedule, owner)
                        .map(|observation| binding.record(observation))
                }))
            })
        else {
            return;
        };
        let arrival = ControlArrival::Schedule {
            schedule,
            observation,
        };
        if checkpoint.reached.send(arrival).is_ok() {
            let _ = timeout_at(expires_at, checkpoint.release).await;
        }
    }

    /// Observe an already completed, fenced handoff or an exact refusal.
    /// The private plan selects the request and original authority before dispatch.
    pub fn observe_handoff(
        &self,
        context: ControlContext,
        token: &OwnershipToken,
        result: &Result<Settlement, OwnershipError>,
    ) {
        if let Some((checkpoint, _registration, _, observation)) =
            self.take_checkpoint(context, |binding| {
                let binding = binding?;
                let observation = binding.scope.observe_handoff(context, token, result)?;
                Some(binding.record(observation))
            })
        {
            let _ = checkpoint
                .reached
                .send(ControlArrival::Handoff(observation));
        }
    }
}

#[async_trait::async_trait]
impl ControlCheckpoint for Registry {
    async fn after_schedule(&self, context: ControlContext, outcome: ControlSchedule) {
        self.reach(context, outcome, None, None).await;
    }

    async fn after_durable_schedule(
        &self,
        operation: ControlOperation,
        context: ControlContext,
        outcome: ControlSchedule,
        owner: Option<&OwnershipToken>,
    ) {
        self.reach(context, outcome, Some(operation), owner).await;
    }
}

struct Registration {
    registry: Registry,
    context: ControlContext,
    generation: Arc<()>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut entries = self
            .registry
            .entries
            .lock()
            .expect("checkpoint registry lock");
        if entries
            .get(&self.context)
            .is_some_and(|entry| Arc::ptr_eq(&entry.generation, &self.generation))
        {
            entries.remove(&self.context);
        }
    }
}

/// Owns the one-use barrier. Dropping it disarms an unreached barrier or
/// resumes the original handler if it is already waiting.
pub struct ArmedControl {
    registration: Registration,
    reached: Option<oneshot::Receiver<ControlArrival>>,
    captured_owner: Option<CapturedOwner>,
    release: oneshot::Sender<()>,
    expires_at: Instant,
}

/// Proof that the exact associated request reached this arm's barrier.
pub struct ReachedControl {
    generation: Arc<()>,
    observation: Option<SelectedObservation>,
    pub schedule: ControlSchedule,
}

impl ReachedControl {
    pub fn qualification_observation(&self) -> Option<&SelectedObservation> {
        self.observation.as_ref()
    }
}

impl ArmedControl {
    pub async fn reached(&mut self) -> Option<ReachedControl> {
        let ControlArrival::Schedule {
            schedule,
            observation,
        } = self.next_arrival().await?
        else {
            return None;
        };
        Some(ReachedControl {
            generation: self.registration.generation.clone(),
            observation,
            schedule,
        })
    }

    async fn handoff(&mut self) -> Option<SelectedObservation> {
        match self.next_arrival().await? {
            ControlArrival::Handoff(observation) => Some(observation),
            ControlArrival::Schedule { .. } => None,
        }
    }

    async fn next_arrival(&mut self) -> Option<ControlArrival> {
        let receiver = self.reached.as_mut()?;
        if Instant::now() >= self.expires_at {
            self.reached = None;
            return None;
        }
        let outcome = timeout_at(self.expires_at, receiver).await;
        self.reached = None;
        let arrival = outcome.ok()?.ok()?;
        if Instant::now() >= self.expires_at {
            return None;
        }
        Some(arrival)
    }

    /// Consume the capture only while its linked request is still at the barrier.
    pub fn cancel_owner(&mut self, reached: &ReachedControl) -> bool {
        if !Arc::ptr_eq(&reached.generation, &self.registration.generation)
            || Instant::now() >= self.expires_at
            || self.release.is_closed()
        {
            return false;
        }
        self.captured_owner
            .take()
            .is_some_and(CapturedOwner::cancel)
    }

    /// Release only the barrier owned by this arm.
    pub fn release(self) {
        let Self {
            release,
            registration,
            ..
        } = self;
        let _ = release.send(());
        drop(registration);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
