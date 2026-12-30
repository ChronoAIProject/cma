//! Receiver-side Sandbox and Agent authority. Challenge time precedes the manager's Mongo
//! renewal, so this monotonic lease expires first without shared wall clocks.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cma_runtime::decisions::Revocation;
use cma_runtime::observed_owner::{
    observed_owner_admissible, observed_owner_advances, observed_owner_revocation,
    observed_owner_supersedes, ObservedOwner, OwnerIdentity,
};
use cma_runtime_wire::owner_protocol::{
    OwnerAcknowledgement, OwnerChallenge, OwnerConfirmation, SandboxOwnerAcknowledgement,
    SandboxOwnerChallenge, SandboxOwnerConfirmation, SandboxTransportOwner, TransportOwner,
    OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS, SANDBOX_RECEIVER_LEASE_MS,
};
use tokio::sync::{watch, OwnedRwLockReadGuard};
use tokio::time::Instant;

use crate::failure::{Result, RuntimeError};

mod persistence;
mod session;
pub(crate) use session::OwnerSession;

const MAX_GATES: usize = 4_096;
const MAX_CHALLENGES: usize = 16;

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Owner {
    Agent(TransportOwner),
    Sandbox(SandboxTransportOwner),
}

impl Owner {
    fn observed(&self) -> ObservedOwner<'_> {
        match self {
            Self::Agent(owner) => ObservedOwner {
                protocol: owner.protocol,
                member: &owner.instance_id,
                epoch: owner.epoch,
                identity: OwnerIdentity::Agent { agent: &owner.agent_id },
            },
            Self::Sandbox(owner) => ObservedOwner {
                protocol: owner.protocol,
                member: &owner.instance_id,
                epoch: owner.epoch,
                identity: OwnerIdentity::Sandbox {
                    sandbox: &owner.runtime.sandbox_id,
                    generation: owner.runtime.generation,
                    home: &owner.runtime.home_identity,
                    boot: &owner.runtime.boot_id,
                },
            },
        }
    }

    fn lease_ms(&self) -> u64 {
        match self {
            Self::Agent(_) => RECEIVER_LEASE_MS,
            Self::Sandbox(_) => SANDBOX_RECEIVER_LEASE_MS,
        }
    }
}

#[derive(Clone, Copy)]
enum Scope<'a> {
    Agent(&'a str),
    Sandbox(&'a str),
}

impl Scope<'_> {
    fn includes(self, owner: &Owner) -> bool {
        match (self, owner) {
            (Self::Agent(id), Owner::Agent(owner)) => {
                owner.agent_id == id && owner.validate().is_ok()
            }
            (Self::Sandbox(id), Owner::Sandbox(owner)) => {
                owner.runtime.sandbox_id == id && owner.validate().is_ok()
            }
            _ => false,
        }
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    owner: Option<Owner>,
    required: bool,
    retired: bool,
    revision: u64,
}

struct Challenge {
    owner: Owner,
    deadline: Instant,
}

struct GateState {
    record: Record,
    deadline: Option<Instant>,
    challenges: BTreeMap<String, Challenge>,
}

#[derive(Clone, Default)]
struct Supersession {
    owner: Option<Owner>,
    revoked: bool,
}

impl Supersession {
    // formal: core — Decide supersession from the observed complete owners. | observed_owner::observed_owner_supersedes
    fn supersedes(&self, session: &Option<Owner>) -> bool {
        observed_owner_supersedes(
            self.owner.as_ref().map(Owner::observed),
            session.as_ref().map(Owner::observed),
            self.revoked,
        )
    }

    // formal: core — Apply a checked announcement before changing the watch state. | observed_owner::observed_owner_advances
    fn advance(&mut self, owner: Owner, revoked: bool) -> bool {
        let newer = observed_owner_advances(
            self.owner.as_ref().map(Owner::observed),
            owner.observed(),
            self.revoked,
            revoked,
        );
        if newer {
            self.owner = Some(owner);
            self.revoked = revoked;
        }
        newer
    }
}

struct Gate {
    state: Arc<tokio::sync::Mutex<GateState>>,
    effects: Arc<tokio::sync::RwLock<()>>,
    changed: watch::Sender<()>,
    supersession: watch::Sender<Supersession>,
    path: PathBuf,
}

impl OwnerSession {
    pub(crate) fn is_superseded(&self) -> bool {
        self.gate.supersession.borrow().supersedes(&self.owner)
    }

    pub(crate) async fn superseded(&self) {
        let mut watch = self.gate.supersession.subscribe();
        let _ = watch.wait_for(|state| state.supersedes(&self.owner)).await;
    }
}

pub(crate) struct OwnershipPermit {
    _effect: OwnedRwLockReadGuard<()>,
    deadline: Option<Instant>,
}

impl OwnershipPermit {
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}

pub(crate) struct ManagerOwnership {
    root: PathBuf,
    gates: Mutex<BTreeMap<PathBuf, Arc<Gate>>>,
}

impl ManagerOwnership {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            gates: Mutex::new(BTreeMap::new()),
        }
    }

    fn gate(&self, scope: Scope<'_>) -> Result<Arc<Gate>> {
        use sha2::{Digest, Sha256};
        let path = match scope {
            Scope::Agent(agent) if !agent.is_empty() && agent.len() <= 128 => self
                .root
                .join(format!("{:x}.json", Sha256::digest(agent.as_bytes()))),
            Scope::Sandbox(_) => self.root.join("sandbox.json"),
            Scope::Agent(_) => return Err(refused()),
        };
        let mut gates = self.gates.lock().unwrap();
        if let Some(gate) = gates.get(&path) {
            return Ok(gate.clone());
        }
        if gates.len() >= MAX_GATES {
            gates.retain(|_, gate| {
                Arc::strong_count(gate) > 1
                    || gate.state.try_lock().map_or(true, |state| {
                        state.deadline.is_some_and(|until| until > Instant::now())
                            || state
                                .challenges
                                .values()
                                .any(|challenge| challenge.deadline > Instant::now())
                    })
            });
        }
        if gates.len() >= MAX_GATES {
            return Err(refused());
        }
        let record = persistence::load(&path, scope)?;
        let initial_supersession = Supersession {
            owner: record.owner.clone(),
            revoked: record.retired,
        };
        let gate = Arc::new(Gate {
            state: Arc::new(tokio::sync::Mutex::new(GateState {
                record,
                deadline: None,
                challenges: BTreeMap::new(),
            })),
            effects: Arc::new(tokio::sync::RwLock::new(())),
            changed: watch::channel(()).0,
            supersession: watch::channel(initial_supersession).0,
            path: path.clone(),
        });
        gates.insert(path, gate.clone());
        Ok(gate)
    }

    pub(crate) async fn challenge(&self, owner: TransportOwner) -> Result<OwnerChallenge> {
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Agent(&owner.agent_id))?;
        let nonce = Self::issue_challenge(&gate, Owner::Agent(owner)).await?;
        Ok(OwnerChallenge {
            protocol: OWNER_PROTOCOL_VERSION,
            nonce,
            valid_for_ms: RECEIVER_LEASE_MS,
        })
    }

    pub(crate) async fn sandbox_watermark(
        &self,
        receiver: &cma_runtime_wire::wire::v4::RuntimeIdentity,
    ) -> Result<cma_runtime_wire::owner_protocol::SandboxOwnerWatermark> {
        use cma_runtime_wire::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};

        let scope = Scope::Sandbox(&receiver.sandbox_id);
        let gate = self.gate(scope)?;
        let _state = gate.state.lock().await;
        // A failed publication can leave a conservative in-memory record.
        // Consult the persisted record while the gate serializes its writers.
        let durable = persistence::load(&gate.path, scope)?;
        let record = match durable.owner {
            None => SandboxOwnerRecord::Absent,
            Some(Owner::Sandbox(owner)) => SandboxOwnerRecord::Present {
                owner,
                retired: durable.retired,
            },
            Some(Owner::Agent(_)) => return Err(refused()),
        };
        let watermark = SandboxOwnerWatermark {
            receiver: receiver.clone(),
            record,
        };
        watermark
            .validate_receiver(receiver)
            .map_err(|_| refused())?;
        Ok(watermark)
    }

    pub(crate) async fn challenge_sandbox(
        &self,
        owner: SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge> {
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Sandbox(&owner.runtime.sandbox_id))?;
        let nonce = Self::issue_challenge(&gate, Owner::Sandbox(owner.clone())).await?;
        Ok(SandboxOwnerChallenge {
            owner,
            nonce,
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn issue_challenge(gate: &Gate, owner: Owner) -> Result<String> {
        let mut state = gate.state.lock().await;
        admissible(&state.record, &owner)?;
        state
            .challenges
            .retain(|_, challenge| challenge.deadline > Instant::now());
        if state.challenges.len() >= MAX_CHALLENGES {
            return Err(refused());
        }
        let nonce = uuid::Uuid::new_v4().to_string();
        state.challenges.insert(
            nonce.clone(),
            Challenge {
                deadline: Instant::now() + Duration::from_millis(owner.lease_ms()),
                owner,
            },
        );
        Ok(nonce)
    }

    pub(crate) async fn confirm(
        &self,
        confirmation: OwnerConfirmation,
    ) -> Result<OwnerAcknowledgement> {
        let owner = confirmation.owner;
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Agent(&owner.agent_id))?;
        Self::confirm_owner(&gate, Owner::Agent(owner.clone()), &confirmation.nonce).await?;
        Ok(OwnerAcknowledgement {
            owner,
            protocol: OWNER_PROTOCOL_VERSION,
        })
    }

    pub(crate) async fn confirm_sandbox(
        &self,
        confirmation: SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        let owner = confirmation.owner;
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Sandbox(&owner.runtime.sandbox_id))?;
        Self::confirm_owner(&gate, Owner::Sandbox(owner.clone()), &confirmation.nonce).await?;
        Ok(SandboxOwnerAcknowledgement { owner })
    }

    async fn confirm_owner(gate: &Gate, owner: Owner, nonce: &str) -> Result<()> {
        let refresh = {
            let state = gate.state.lock().await;
            let refresh = state.record.owner.as_ref() == Some(&owner)
                && state.record.required
                && !state.record.retired
                && state.deadline.is_some();
            if !refresh {
                let challenge = state.challenges.get(nonce).ok_or_else(refused)?;
                if challenge.owner != owner || challenge.deadline <= Instant::now() {
                    return Err(refused());
                }
                admissible(&state.record, &owner)?;
                gate.supersession
                    .send_if_modified(|current| current.advance(owner.clone(), false));
            }
            refresh
        };
        // Renewals may proceed during an already-authorized long control call.
        // A different epoch waits for prior effects to finish; signaling
        // supersession first lets superseded in-flight mutations abort promptly.
        let _exclusive = if refresh {
            None
        } else {
            Some(gate.effects.clone().write_owned().await)
        };
        let mut state = gate.state.lock().await;
        let challenge = state.challenges.remove(nonce).ok_or_else(refused)?;
        if challenge.owner != owner || challenge.deadline <= Instant::now() {
            return Err(refused());
        }
        admissible(&state.record, &owner)?;
        let mut next = state.record.clone();
        if next.owner.as_ref() != Some(&owner) || !next.required {
            next.revision = next.revision.checked_add(1).ok_or_else(refused)?;
        }
        next.owner = Some(owner.clone());
        next.required = true;
        next.retired = false;
        if !refresh {
            publish(gate, &mut state, &next)?;
        }
        state.record = next;
        state.deadline = Some(if refresh {
            state
                .deadline
                .map_or(challenge.deadline, |until| until.max(challenge.deadline))
        } else {
            challenge.deadline
        });
        gate.changed.send_replace(());
        Ok(())
    }

    pub(crate) async fn revoke(&self, owner: TransportOwner) -> Result<OwnerAcknowledgement> {
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Agent(&owner.agent_id))?;
        Self::revoke_owner(&gate, Owner::Agent(owner.clone())).await?;
        Ok(OwnerAcknowledgement {
            owner,
            protocol: OWNER_PROTOCOL_VERSION,
        })
    }

    pub(crate) async fn revoke_sandbox(
        &self,
        owner: SandboxTransportOwner,
    ) -> Result<SandboxOwnerAcknowledgement> {
        owner.validate().map_err(|_| refused())?;
        let gate = self.gate(Scope::Sandbox(&owner.runtime.sandbox_id))?;
        Self::revoke_owner(&gate, Owner::Sandbox(owner.clone())).await?;
        Ok(SandboxOwnerAcknowledgement { owner })
    }

    async fn revoke_owner(gate: &Gate, owner: Owner) -> Result<()> {
        {
            let state = gate.state.lock().await;
            if !revoke_applicable(&state.record, &owner)? {
                return Ok(());
            }
            gate.supersession
                .send_if_modified(|current| current.advance(owner.clone(), true));
        }
        let _exclusive = gate.effects.clone().write_owned().await;
        let mut state = gate.state.lock().await;
        if !revoke_applicable(&state.record, &owner)? {
            return Ok(());
        }
        let mut next = state.record.clone();
        next.owner = Some(owner);
        next.required = true;
        next.retired = true;
        next.revision = next.revision.checked_add(1).ok_or_else(refused)?;
        publish(gate, &mut state, &next)?;
        state.record = next;
        state.deadline = None;
        state.challenges.clear();
        gate.changed.send_replace(());
        Ok(())
    }

    pub(crate) async fn session(
        &self,
        agent: &str,
        owner: Option<TransportOwner>,
    ) -> Result<OwnerSession> {
        if owner.as_ref().is_some_and(|owner| owner.agent_id != agent) {
            return Err(refused());
        }
        self.session_for(Scope::Agent(agent), owner.map(Owner::Agent))
            .await
    }

    pub(crate) async fn sandbox_session(
        &self,
        sandbox: &str,
        owner: Option<SandboxTransportOwner>,
    ) -> Result<OwnerSession> {
        self.session_for(Scope::Sandbox(sandbox), owner.map(Owner::Sandbox))
            .await
    }

    async fn session_for(&self, scope: Scope<'_>, owner: Option<Owner>) -> Result<OwnerSession> {
        if owner.as_ref().is_some_and(|owner| !scope.includes(owner)) {
            return Err(refused());
        }
        let gate = self.gate(scope)?;
        let revision = gate.state.lock().await.record.revision;
        let session = OwnerSession {
            gate,
            owner,
            revision,
        };
        session.permit().await?;
        Ok(session)
    }
}

fn publish(gate: &Gate, state: &mut GateState, next: &Record) -> Result<()> {
    if let Err(error) = persistence::save(&gate.path, next) {
        // A rename may have succeeded before the directory sync failed.
        // Keep the conservative watermark and require a durable confirmation
        // before this epoch can serve again.
        state.record = next.clone();
        state.deadline = None;
        state.challenges.clear();
        gate.changed.send_replace(());
        return Err(error);
    }
    Ok(())
}

// formal: core — Map the checked revocation disposition into the existing refusal. | observed_owner::observed_owner_revocation
fn revoke_applicable(record: &Record, owner: &Owner) -> Result<bool> {
    match observed_owner_revocation(record.owner.as_ref().map(Owner::observed), owner.observed()) {
        Revocation::IgnoreObsolete => Ok(false),
        Revocation::RefuseConflictingOwner => Err(refused()),
        Revocation::Record => Ok(true),
    }
}

// formal: core — Map the checked owner admission into the existing refusal. | observed_owner::observed_owner_admissible
fn admissible(record: &Record, owner: &Owner) -> Result<()> {
    if observed_owner_admissible(
        record.owner.as_ref().map(Owner::observed),
        owner.observed(),
        record.retired,
    ) {
        Ok(())
    } else {
        Err(refused())
    }
}

pub(crate) fn refused() -> RuntimeError {
    RuntimeError::rejected(
        "manager_ownership_stale",
        "Agent Manager transport authority is missing, stale or expired",
    )
}

#[cfg(test)]
mod tests;
