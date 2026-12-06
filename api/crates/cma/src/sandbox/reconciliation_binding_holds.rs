//! Process-local scheduling only. Holds add protection; they never grant authority.
use layer2_core::{sandbox::Sandbox, SandboxId, SubjectId};
use layer3_adapter::{agent_sandbox::NativePoolClaim, HomeVolumeAttachment, RuntimeObservation};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct BindingHolds {
    holds: Mutex<BTreeMap<SandboxId, Hold>>,
    metrics_enabled: AtomicBool,
    diagnostics_enabled: AtomicBool,
}

struct Hold {
    attempts: u32,
    ready_at: Instant,
    reason: &'static str,
    revision_churn: bool,
    resources: BindingResources,
    diagnostic: Option<Diagnostic>,
}

#[derive(Default)]
pub(super) struct BindingResources {
    ids: BTreeSet<String>,
    handles: BTreeSet<String>,
    volumes: BTreeSet<String>,
    storage_generations: BTreeSet<String>,
    claims: BTreeSet<String>,
}

struct Diagnostic {
    owner: Option<SubjectId>,
    first_held_at: Option<SystemTime>,
    retrying: bool,
    adapter_unavailable: bool,
}

#[path = "reconciliation_binding_observation.rs"]
pub(super) mod observation;

impl BindingResources {
    fn protect(&mut self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        self.include_sandbox(sandbox);
        self.include_runtime_aliases(inventory);
    }

    pub(super) fn from_global_authority<'a>(
        sandboxes: impl IntoIterator<Item = &'a Sandbox>,
        inventory: &[RuntimeObservation],
    ) -> Self {
        let mut resources = Self::default();
        for sandbox in sandboxes {
            resources.include_sandbox(sandbox);
        }
        resources.include_runtime_aliases(inventory);
        resources
    }

    pub(super) fn include_sandbox(&mut self, sandbox: &Sandbox) {
        self.ids.insert(sandbox.id.to_string());
        for binding in sandbox
            .runtime
            .iter()
            .chain(sandbox.lifecycle.suspended_runtime.as_deref())
        {
            self.handles.insert(binding.runtime_id.clone());
        }
        for home in sandbox.lifecycle.home.iter().chain(
            sandbox
                .lifecycle
                .superseded_homes
                .iter()
                .map(|entry| &entry.home),
        ) {
            self.ids.insert(home.request.sandbox_id.clone());
            self.volumes.insert(home.request.volume_id.clone());
            if let Some(receipt) = &home.receipt {
                self.storage_generations
                    .insert(receipt.storage_generation.clone());
                if let Some(origin) = &receipt.native_authority {
                    self.claims.insert(origin.claim.uid.clone());
                }
            }
            if let Some(claim) = home
                .native_pool
                .as_ref()
                .and_then(|pool| pool.claim.as_ref())
            {
                self.claims.insert(claim.uid.clone());
            }
        }
    }

    pub(super) fn include_quarantined(
        &mut self,
        ids: BTreeSet<String>,
        handles: BTreeSet<String>,
        volumes: BTreeSet<String>,
        storage_generations: BTreeSet<String>,
        claims: BTreeSet<String>,
    ) {
        self.ids.extend(ids);
        self.handles.extend(handles);
        self.volumes.extend(volumes);
        self.storage_generations.extend(storage_generations);
        self.claims.extend(claims);
    }

    pub(super) fn include_runtime_aliases(&mut self, inventory: &[RuntimeObservation]) {
        // A conflicting handle can advertise a different logical owner. Protect
        // its claim/home too, rather than interpreting the mismatch as orphanhood.
        for runtime in inventory {
            if self.handles.contains(runtime.handle.as_str()) {
                self.ids.insert(runtime.sandbox_id.clone());
            }
        }
    }

    pub(super) fn protects_runtime(&self, runtime: &RuntimeObservation) -> bool {
        self.ids.contains(&runtime.sandbox_id) || self.handles.contains(runtime.handle.as_str())
    }

    pub(super) fn protects_home(&self, home: &HomeVolumeAttachment) -> bool {
        self.ids.contains(&home.request.sandbox_id)
            || self.volumes.contains(&home.request.volume_id)
            || self
                .storage_generations
                .contains(&home.receipt.storage_generation)
            || home
                .receipt
                .native_authority
                .as_ref()
                .is_some_and(|origin| self.claims.contains(&origin.claim.uid))
    }

    pub(super) fn protects_claim(&self, claim: &NativePoolClaim) -> bool {
        self.ids.contains(&claim.request.home.sandbox_id)
            || self.volumes.contains(&claim.request.home.volume_id)
            || self.claims.contains(&claim.uid)
    }
}

pub(super) const RUNTIME_PROOF_AGE: Duration = Duration::from_secs(5);
const RELEASES_PER_PROOF: usize = 32;

pub(super) struct RuntimeProof {
    live_sandboxes: HashSet<String>,
    exact_sandbox: Option<String>,
    valid_until: Instant,
    remaining: usize,
}

impl RuntimeProof {
    pub(super) fn new(runtimes: Vec<RuntimeObservation>, started_at: Instant) -> Self {
        Self {
            live_sandboxes: runtimes
                .into_iter()
                .map(|runtime| runtime.sandbox_id)
                .collect(),
            exact_sandbox: None,
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: RELEASES_PER_PROOF,
        }
    }

    pub(super) fn for_candidate(sandbox_id: String, present: bool, started_at: Instant) -> Self {
        let live_sandboxes = if present {
            HashSet::from([sandbox_id.clone()])
        } else {
            HashSet::new()
        };
        Self {
            live_sandboxes,
            exact_sandbox: Some(sandbox_id),
            valid_until: started_at + RUNTIME_PROOF_AGE,
            remaining: 1,
        }
    }

    pub(super) fn is_current_for(&self, sandbox_id: &str) -> bool {
        self.remaining != 0
            && Instant::now() < self.valid_until
            && self
                .exact_sandbox
                .as_deref()
                .is_none_or(|exact| exact == sandbox_id)
    }

    pub(super) fn fleet_expired(&self) -> bool {
        self.exact_sandbox.is_none() && Instant::now() >= self.valid_until
    }

    pub(super) fn candidate_expired(&self, sandbox_id: &str) -> bool {
        self.remaining != 0
            && self.exact_sandbox.as_deref() == Some(sandbox_id)
            && Instant::now() >= self.valid_until
    }

    pub(super) fn protects(&self, sandbox_id: &str) -> bool {
        self.live_sandboxes.contains(sandbox_id)
    }

    pub(super) fn consume(&mut self) {
        self.remaining -= 1;
    }
}

impl BindingHolds {
    pub(super) fn set_metrics(&self, enabled: bool) {
        self.metrics_enabled.store(enabled, Ordering::Relaxed);
    }

    pub(super) fn enable_diagnostics(&self) {
        self.diagnostics_enabled.store(true, Ordering::Relaxed);
    }

    /// Scheduling hint only: the same fresh authority checks still run on retry.
    pub(super) fn reserved_retry_due(&self, id: &SandboxId, bounded: bool) -> bool {
        self.holds.lock().unwrap().get(id).is_some_and(|hold| {
            hold.attempts > 0
                && Instant::now() >= hold.ready_at
                && (matches!(hold.reason, "deadline" | "cancelled")
                    || bounded && hold.reason == "raced")
        })
    }

    pub(super) fn begin<'a>(
        &'a self,
        sandbox: &Sandbox,
        inventory: &[RuntimeObservation],
    ) -> Option<BindingAttempt<'a>> {
        let mut holds = self.holds.lock().unwrap();
        let hold = holds.entry(sandbox.id.clone()).or_insert_with(|| Hold {
            attempts: 0,
            ready_at: Instant::now(),
            reason: "cancelled",
            revision_churn: false,
            resources: BindingResources::default(),
            diagnostic: self
                .diagnostics_enabled
                .load(Ordering::Relaxed)
                .then(|| Diagnostic {
                    owner: (!sandbox.owner.as_str().is_empty()
                        && sandbox.owner.as_str().len() <= 512
                        && !sandbox.owner.as_str().chars().any(char::is_control))
                    .then(|| sandbox.owner.clone()),
                    first_held_at: None,
                    retrying: false,
                    adapter_unavailable: false,
                }),
        });
        hold.resources.protect(sandbox, inventory);
        if Instant::now() < hold.ready_at {
            return None;
        }
        hold.attempts = hold.attempts.saturating_add(1);
        hold.revision_churn = false;
        if let Some(diagnostic) = &mut hold.diagnostic {
            diagnostic.retrying = true;
        }
        Some(BindingAttempt {
            holds: self,
            id: sandbox.id.clone(),
            complete: false,
        })
    }

    // Only a complete, validated global scan can retire an absent hold. Fresh
    // pool/owned/provider fences still decide every subsequent reclamation.
    pub(super) fn retain_authority(&self, authority: &BTreeMap<SandboxId, Sandbox>) {
        self.holds
            .lock()
            .unwrap()
            .retain(|id, _| authority.contains_key(id));
    }

    pub(super) fn observe_inventory(&self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        if let Some(hold) = self.holds.lock().unwrap().get_mut(&sandbox.id) {
            hold.resources.protect(sandbox, inventory);
        }
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|hold| hold.resources.ids.contains(id))
    }

    /// A Sandbox held only because durable revision churn raced its own
    /// binding observation may still receive bounded manual runtime-update
    /// admission checks on fresh authority, while keeping orphan protection
    /// and inactivity-pause exclusion intact.
    pub(super) fn allows_manual_update(&self, id: &SandboxId) -> bool {
        let holds = self.holds.lock().unwrap();
        let mut saw_own_revision_churn = false;
        for (held_id, hold) in holds.iter() {
            if !hold.resources.ids.contains(id.as_str()) {
                continue;
            }
            if held_id == id && hold.reason == "raced" && hold.revision_churn {
                saw_own_revision_churn = true;
            } else {
                return false;
            }
        }
        saw_own_revision_churn
    }

    pub(super) fn held_sandbox_ids(&self) -> HashSet<String> {
        let holds = self.holds.lock().unwrap();
        let mut ids = HashSet::with_capacity(holds.len());
        for (id, hold) in holds.iter() {
            ids.insert(id.to_string());
            ids.extend(hold.resources.ids.iter().cloned());
        }
        ids
    }

    pub(super) fn protects_runtime(&self, runtime: &RuntimeObservation) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|hold| hold.resources.protects_runtime(runtime))
    }

    pub(super) fn protects_home(&self, home: &HomeVolumeAttachment) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|hold| hold.resources.protects_home(home))
    }

    pub(super) fn protects_claim(&self, claim: &NativePoolClaim) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|hold| hold.resources.protects_claim(claim))
    }

    pub(super) fn failed(&self, id: &SandboxId, reason: &'static str) {
        self.record_failure(id, reason, false);
    }

    fn record_failure(&self, id: &SandboxId, reason: &'static str, revision_churn: bool) {
        let mut holds = self.holds.lock().unwrap();
        let hold = holds
            .get_mut(id)
            .expect("attempt retains protection until success");
        let seconds = 30u64
            .saturating_mul(1 << hold.attempts.saturating_sub(1).min(4))
            .min(300);
        hold.ready_at = Instant::now() + Duration::from_secs(seconds);
        hold.reason = reason;
        hold.revision_churn = revision_churn;
        if let Some(diagnostic) = &mut hold.diagnostic {
            diagnostic.first_held_at.get_or_insert_with(SystemTime::now);
            diagnostic.retrying = false;
        }
    }

    pub(super) fn report_on_drop(&self) -> ReportOnDrop<'_> {
        ReportOnDrop(self)
    }

    fn report(&self) {
        let holds = self.holds.lock().unwrap();
        for reason in [
            "cancelled",
            "raced",
            "deadline",
            "unavailable",
            "corrupt",
            "conflict",
            "refused",
        ] {
            let count = holds.values().filter(|hold| hold.reason == reason).count();
            if count > 0 {
                tracing::info!(parent: None, reason, held_bindings = count, "sandbox binding holds");
            }
        }
        tracing::info!(parent: None, held_bindings = holds.len(), "sandbox binding hold summary");
        if self.metrics_enabled.load(Ordering::Relaxed) {
            metrics::gauge!("cma_sandbox_binding_holds_local").set(holds.len() as f64);
        }
    }
}

pub(super) struct BindingAttempt<'a> {
    holds: &'a BindingHolds,
    id: SandboxId,
    complete: bool,
}

impl BindingAttempt<'_> {
    pub(super) fn observe(&self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        self.holds
            .holds
            .lock()
            .unwrap()
            .get_mut(&self.id)
            .unwrap()
            .resources
            .protect(sandbox, inventory);
    }
    pub(super) fn complete(mut self) {
        self.holds.holds.lock().unwrap().remove(&self.id);
        self.complete = true;
    }

    /// Retain protection after a durable CAS race. This is retryable and is
    /// reported separately from cancellation of the sweep operation.
    pub(super) fn raced(mut self) {
        self.holds.failed(&self.id, "raced");
        self.complete = true;
    }

    /// Retain protection after repeated durable revision churn on an unchanged
    /// binding, while still allowing bounded manual update admission on fresh
    /// authority.
    pub(super) fn revision_raced(mut self) {
        self.holds.record_failure(&self.id, "raced", true);
        self.complete = true;
    }

    pub(super) fn refused(mut self) {
        self.holds.failed(&self.id, "refused");
        self.complete = true;
    }

    /// Retain protection after a transient runtime failure at startup. The
    /// background sweep retries it with fresh reads under the same fences.
    pub(super) fn unavailable(mut self) {
        self.holds.failed(&self.id, "unavailable");
        if let Some(diagnostic) = self
            .holds
            .holds
            .lock()
            .unwrap()
            .get_mut(&self.id)
            .and_then(|hold| hold.diagnostic.as_mut())
        {
            diagnostic.adapter_unavailable = true;
        }
        self.complete = true;
    }
}

impl Drop for BindingAttempt<'_> {
    fn drop(&mut self) {
        if !self.complete {
            // Includes outer cancellation and timeout. No lease or pending I/O
            // survives the attempt, and the delay starts at completion/drop.
            self.holds.failed(&self.id, "cancelled");
        }
    }
}

/// Emit hold counts even when the total-work budget cancels the sweep future.
pub(super) struct ReportOnDrop<'a>(&'a BindingHolds);
impl Drop for ReportOnDrop<'_> {
    fn drop(&mut self) {
        self.0.report();
    }
}
