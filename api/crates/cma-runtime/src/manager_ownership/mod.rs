//! Receiver-side Sandbox and Agent authority. Challenge time precedes the manager's Mongo
//! renewal, so this monotonic lease expires first without shared wall clocks.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cma_runtime::decisions::Revocation;
#[cfg(test)]
use cma_runtime::manager_ownership_plan::MAX_GATES;
use cma_runtime::manager_ownership_plan::{
    manager_challenge, manager_challenge_limit, manager_confirm_record, manager_confirm_revision,
    manager_deadline_source, manager_gate_full, manager_inspect_gate, manager_live_deadline,
    manager_persist_confirmation, manager_publish_failure, manager_record_path, manager_refresh,
    manager_revoke_record, manager_scope, manager_session_agent, manager_watermark,
    ManagerChallenge, ManagerDeadline, ManagerPublicationEffect, ManagerRecordPath, ManagerScope,
    ManagerWatermark, ManagerWatermarkInput,
};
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
                identity: OwnerIdentity::Agent {
                    agent: &owner.agent_id,
                },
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

impl<'a> Scope<'a> {
    // formal: no decision — Project the scope kind and exact identifier.
    fn observed(self) -> ManagerScope<'a> {
        match self {
            Self::Agent(agent) => ManagerScope::Agent(agent),
            Self::Sandbox(sandbox) => ManagerScope::Sandbox(sandbox),
        }
    }

    // formal: core — Validate only tokens for the exact scope. | manager_ownership_plan::manager_scope
    fn includes(self, owner: &Owner) -> bool {
        manager_scope(self.observed(), owner.observed())
            && match owner {
                Owner::Agent(owner) => owner.validate().is_ok(),
                Owner::Sandbox(owner) => owner.validate().is_ok(),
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

    // formal: core — Order scoped path selection and capacity before loading the durable gate. | manager_ownership_plan::manager_record_path
    fn gate(&self, scope: Scope<'_>) -> Result<Arc<Gate>> {
        use sha2::{Digest, Sha256};
        let path = match manager_record_path(scope.observed()) {
            ManagerRecordPath::HashAgent(agent) => self
                .root
                .join(format!("{:x}.json", Sha256::digest(agent.as_bytes()))),
            ManagerRecordPath::Literal(name) => self.root.join(name),
            ManagerRecordPath::Refuse => return Err(refused()),
        };
        let mut gates = self.gates.lock().unwrap();
        if let Some(gate) = gates.get(&path) {
            return Ok(gate.clone());
        }
        if manager_gate_full(gates.len()) {
            gates.retain(|_, gate| {
                !manager_inspect_gate(Arc::strong_count(gate))
                    || gate.state.try_lock().map_or(true, |state| {
                        state
                            .deadline
                            .is_some_and(|until| manager_live_deadline(remaining_ns(until)))
                            || state.challenges.values().any(|challenge| {
                                manager_live_deadline(remaining_ns(challenge.deadline))
                            })
                    })
            });
        }
        if manager_gate_full(gates.len()) {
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

    // formal: core — Return the checked Sandbox record from the durable gate. | manager_ownership_plan::manager_watermark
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
        let owner = match durable.owner {
            None => ManagerWatermarkInput::Empty,
            Some(Owner::Agent(_)) => ManagerWatermarkInput::Agent,
            Some(Owner::Sandbox(owner)) => ManagerWatermarkInput::Sandbox(owner),
        };
        let record = match manager_watermark(owner, durable.retired) {
            ManagerWatermark::Absent => SandboxOwnerRecord::Absent,
            ManagerWatermark::Present(owner, retired) => {
                SandboxOwnerRecord::Present { owner, retired }
            }
            ManagerWatermark::Refuse => return Err(refused()),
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

    // formal: core — Admit a new challenge only below the retained limit. | manager_ownership_plan::manager_challenge_limit
    async fn issue_challenge(gate: &Gate, owner: Owner) -> Result<String> {
        let mut state = gate.state.lock().await;
        admissible(&state.record, &owner)?;
        state
            .challenges
            .retain(|_, challenge| manager_live_deadline(remaining_ns(challenge.deadline)));
        if !manager_challenge_limit(state.challenges.len()) {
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

    // formal: core — Match the retained challenge and apply the checked confirmation and revision. | manager_ownership_plan::manager_confirm_revision
    async fn confirm_owner(gate: &Gate, owner: Owner, nonce: &str) -> Result<()> {
        let refresh = {
            let state = gate.state.lock().await;
            let refresh = manager_refresh(
                state.record.owner.as_ref().map(Owner::observed),
                owner.observed(),
                state.record.required,
                state.record.retired,
                state.deadline.is_some(),
            );
            if !refresh {
                let challenge = state.challenges.get(nonce).ok_or_else(refused)?;
                confirm_challenge(challenge, &owner)?;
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
        confirm_challenge(&challenge, &owner)?;
        admissible(&state.record, &owner)?;
        let mut next = state.record.clone();
        let revision = manager_confirm_revision(
            next.revision,
            next.owner.as_ref().map(Owner::observed),
            owner.observed(),
            next.required,
        )
        .ok_or_else(refused)?;
        let selected = manager_confirm_record(owner.clone(), revision);
        next.revision = selected.revision;
        next.owner = Some(selected.owner);
        next.required = selected.required;
        next.retired = selected.retired;
        if manager_persist_confirmation(refresh) {
            publish(gate, &mut state, &next)?;
        }
        state.record = next;
        let prior = state.deadline;
        let relative = if refresh {
            prior
                .and_then(|until| until.checked_duration_since(challenge.deadline))
                .map(|time| time.as_nanos())
        } else {
            None
        };
        let deadline = match manager_deadline_source(refresh, relative) {
            ManagerDeadline::Prior => prior.expect("the prior deadline was observed"),
            ManagerDeadline::Challenge => challenge.deadline,
        };
        state.deadline = Some(deadline);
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

    // formal: core — Publish the checked retired owner and checked next revision. | manager_ownership_plan::manager_revoke_record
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
        let selected = manager_revoke_record(owner, next.revision).ok_or_else(refused)?;
        next.owner = Some(selected.owner);
        next.required = selected.required;
        next.retired = selected.retired;
        next.revision = selected.revision;
        publish(gate, &mut state, &next)?;
        state.record = next;
        state.deadline = None;
        state.challenges.clear();
        gate.changed.send_replace(());
        Ok(())
    }

    // formal: core — Refuse a token for a different Agent before obtaining a receiver session. | manager_ownership_plan::manager_session_agent
    pub(crate) async fn session(
        &self,
        agent: &str,
        owner: Option<TransportOwner>,
    ) -> Result<OwnerSession> {
        if !manager_session_agent(agent, owner.as_ref().map(|owner| owner.agent_id.as_str())) {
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

// formal: core — Check challenge identity first, then its actual remaining time. | manager_ownership_plan::manager_challenge
fn confirm_challenge(challenge: &Challenge, owner: &Owner) -> Result<()> {
    let retained = challenge.owner.observed();
    let wanted = owner.observed();
    if !matches!(
        manager_challenge(retained, wanted, None),
        ManagerChallenge::ReadClock
    ) || !matches!(
        manager_challenge(retained, wanted, Some(remaining_ns(challenge.deadline))),
        ManagerChallenge::Confirm
    ) {
        return Err(refused());
    }
    Ok(())
}

// formal: no decision — Project the library's checked remaining duration in nanoseconds.
fn remaining_ns(until: Instant) -> Option<u128> {
    until
        .checked_duration_since(Instant::now())
        .map(|time| time.as_nanos())
}

// formal: core — Revoke serving access and retain the conservative record on publication failure. | manager_ownership_plan::manager_publish_failure
fn publish(gate: &Gate, state: &mut GateState, next: &Record) -> Result<()> {
    if let Err((error, plan)) = manager_publish_failure(next, persistence::save(&gate.path, next)) {
        // A rename may have succeeded before the directory sync failed.
        for effect in plan {
            match effect {
                ManagerPublicationEffect::RetainRecord(record) => state.record = record.clone(),
                ManagerPublicationEffect::ClearDeadline => state.deadline = None,
                ManagerPublicationEffect::ClearChallenges => state.challenges.clear(),
                ManagerPublicationEffect::Notify => {
                    gate.changed.send_replace(());
                }
            }
        }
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
