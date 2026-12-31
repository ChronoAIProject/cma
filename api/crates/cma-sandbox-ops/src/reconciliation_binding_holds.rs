//! Process-local scheduling only. Holds add protection; they never grant authority.
use crate::operation_rules::{
    binding_alias_member, binding_authority_population, binding_existing_hold,
    BindingAuthorityAlias, BindingAuthorityHome, BindingAuthoritySandbox,
};
use layer2_core::binding_diagnostics::{
    AdapterFailureClass, BindingHold, BindingHoldSample, HoldPhase, HoldReason,
    MAX_HOLDS_PER_REPORTER,
};
use layer2_core::{
    sandbox::{Sandbox, SandboxHome},
    SandboxId, SubjectId,
};
use layer3_adapter::{agent_sandbox::NativePoolClaim, HomeVolumeAttachment, RuntimeObservation};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

#[derive(Default)]
pub struct BindingHolds {
    holds: Mutex<BTreeMap<SandboxId, Hold>>,
    metrics_enabled: AtomicBool,
    runtime_policy: OnceLock<Arc<dyn Fn() -> bool + Send + Sync>>,
    diagnostics_enabled: AtomicBool,
}

struct Hold {
    attempts: u32,
    held_revision: u64,
    ready_at: Instant,
    reason: &'static str,
    revision_churn: bool,
    resources: BindingResources,
    diagnostic: Option<Diagnostic>,
}

#[derive(Default)]
pub struct BindingResources {
    ids: BTreeSet<String>,
    handles: BTreeSet<String>,
    volumes: BTreeSet<String>,
    storage_generations: BTreeSet<String>,
    claims: BTreeSet<String>,
}

struct BindingAliasSnapshot<'a> {
    ids: Vec<&'a str>,
    handles: Vec<&'a str>,
    volumes: Vec<&'a str>,
    storage_generations: Vec<&'a str>,
    claims: Vec<&'a str>,
}

struct Diagnostic {
    owner: Option<SubjectId>,
    first_held_at: Option<SystemTime>,
    retrying: bool,
    adapter_unavailable: bool,
}

impl BindingResources {
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    fn protect(&mut self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        self.include_sandbox(sandbox);
        self.include_runtime_aliases(inventory);
    }

    // formal: core — Populate the full authority inventory before expanding observed runtime aliases | operation_rules::binding_authority_population
    pub fn from_global_authority<'a>(
        sandboxes: impl IntoIterator<Item = &'a Sandbox>,
        inventory: &[RuntimeObservation],
    ) -> Self {
        let mut resources = Self::default();
        resources.include_sandbox_authority(sandboxes);
        resources.include_runtime_aliases(inventory);
        resources
    }

    // formal: core — Use the same exact authority population for a single observed Sandbox | operation_rules::binding_authority_population
    pub fn include_sandbox(&mut self, sandbox: &Sandbox) {
        self.include_sandbox_authority([sandbox]);
    }

    // formal: core — Snapshot every durable authority field and apply the typed alias plan to the resource sets | operation_rules::binding_authority_population
    fn include_sandbox_authority<'a>(&mut self, sandboxes: impl IntoIterator<Item = &'a Sandbox>) {
        let home: for<'b> fn(&'b SandboxHome) -> BindingAuthorityHome<'b> =
            |home| BindingAuthorityHome {
                sandbox: &home.request.sandbox_id,
                volume: &home.request.volume_id,
                receipt: home.receipt.as_ref().map(|receipt| {
                    (
                        receipt.storage_generation.as_str(),
                        receipt
                            .native_authority
                            .as_ref()
                            .map(|origin| origin.claim.uid.as_str()),
                    )
                }),
                assigned_claim: home
                    .native_pool
                    .as_ref()
                    .and_then(|pool| pool.claim.as_ref())
                    .map(|claim| claim.uid.as_str()),
            };
        let inventory: Vec<_> = sandboxes
            .into_iter()
            .map(|sandbox| {
                let superseded: Vec<_> = sandbox
                    .lifecycle
                    .superseded_homes
                    .iter()
                    .map(|entry| home(&entry.home))
                    .collect();
                (sandbox, superseded)
            })
            .collect();
        let authorities: Vec<_> = inventory
            .iter()
            .map(|(sandbox, superseded)| BindingAuthoritySandbox {
                sandbox: sandbox.id.as_str(),
                runtime: sandbox
                    .runtime
                    .as_ref()
                    .map(|runtime| runtime.runtime_id.as_str()),
                suspended_runtime: sandbox
                    .lifecycle
                    .suspended_runtime
                    .as_ref()
                    .map(|runtime| runtime.runtime_id.as_str()),
                home: sandbox.lifecycle.home.as_deref().map(home),
                superseded,
            })
            .collect();
        for alias in binding_authority_population(&authorities) {
            let (set, value) = match alias {
                BindingAuthorityAlias::Sandbox(value) => (&mut self.ids, value),
                BindingAuthorityAlias::Runtime(value) => (&mut self.handles, value),
                BindingAuthorityAlias::Home(value) => (&mut self.volumes, value),
                BindingAuthorityAlias::StorageGeneration(value) => {
                    (&mut self.storage_generations, value)
                }
                BindingAuthorityAlias::Claim(value) => (&mut self.claims, value),
            };
            set.insert(value.to_owned());
        }
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn include_quarantined(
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

    // formal: core — Forward every retained handle and inventory row to the exact alias selector | operation_rules::binding_runtime_alias_selection
    pub fn include_runtime_aliases(&mut self, inventory: &[RuntimeObservation]) {
        let handles: Vec<_> = self.handles.iter().map(String::as_str).collect();
        let observed: Vec<_> = inventory
            .iter()
            .map(|runtime| (runtime.handle.as_str(), runtime.sandbox_id.as_str()))
            .collect();
        let aliases = crate::operation_rules::binding_runtime_alias_selection(&handles, &observed);
        self.ids.extend(aliases.into_iter().map(str::to_owned));
    }

    // formal: core — BTreeSet membership projects the exact Sandbox and runtime handles | operation_rules::runtime_protection
    pub fn protects_runtime(&self, runtime: &RuntimeObservation) -> bool {
        crate::operation_rules::runtime_protection(
            self.ids.contains(&runtime.sandbox_id),
            self.handles.contains(runtime.handle.as_str()),
        )
    }

    // formal: core — BTreeSet membership projects each exact allocation alias from the legacy home | operation_rules::home_protection
    pub fn protects_home(&self, home: &HomeVolumeAttachment) -> bool {
        crate::operation_rules::home_protection(
            self.ids.contains(&home.request.sandbox_id),
            self.volumes.contains(&home.request.volume_id),
            self.storage_generations
                .contains(&home.receipt.storage_generation),
            home.receipt
                .native_authority
                .as_ref()
                .is_some_and(|origin| self.claims.contains(&origin.claim.uid)),
        )
    }

    // formal: core — BTreeSet membership projects the exact Sandbox, home and native claim UID | operation_rules::claim_protection
    pub fn protects_claim(&self, claim: &NativePoolClaim) -> bool {
        crate::operation_rules::claim_protection(
            self.ids.contains(&claim.request.home.sandbox_id),
            self.volumes.contains(&claim.request.home.volume_id),
            self.claims.contains(&claim.uid),
        )
    }
}

impl BindingHolds {
    // formal: blocked — Atomic metrics sampling switch store | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn set_metrics(&self, enabled: bool) {
        self.metrics_enabled.store(enabled, Ordering::Relaxed);
    }

    // formal: blocked — OnceLock retains the first supplied policy reader | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn install_policy(&self, policy: Arc<dyn Fn() -> bool + Send + Sync>) {
        self.runtime_policy.get_or_init(|| policy);
    }

    // formal: blocked — Atomic diagnostics switch store | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn enable_diagnostics(&self) {
        self.diagnostics_enabled.store(true, Ordering::Relaxed);
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn begin<'a>(
        &'a self,
        sandbox: &Sandbox,
        inventory: &[RuntimeObservation],
    ) -> Option<BindingAttempt<'a>> {
        let mut holds = self.holds.lock().unwrap();
        let hold = holds.entry(sandbox.id.clone()).or_insert_with(|| Hold {
            attempts: 0,
            held_revision: sandbox.revision,
            ready_at: Instant::now(),
            reason: "cancelled",
            revision_churn: false,
            resources: BindingResources::default(),
            diagnostic: self
                .diagnostics_enabled
                .load(Ordering::Relaxed)
                .then(|| Diagnostic {
                    owner: crate::retry_rules::diagnostic_identity(
                        sandbox.owner.as_str().len(),
                        512,
                        !sandbox.owner.as_str().chars().any(char::is_control),
                    )
                    .then(|| sandbox.owner.clone()),
                    first_held_at: None,
                    retrying: false,
                    adapter_unavailable: false,
                }),
        });
        hold.held_revision = hold.held_revision.max(sandbox.revision);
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

    // formal: blocked — Snapshot the local hold keys under the mutex. binding_existing_hold admits updates only to the exact original key. | binding_hold_transition::inventory_observation_updates_only_the_exact_existing_hold
    pub fn observe_inventory(&self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        let mut holds = self.holds.lock().unwrap();
        let mut rows: Vec<_> = holds.iter_mut().collect();
        let keys: Vec<_> = rows.iter().map(|(id, _)| id.as_str()).collect();
        if let Some(index) = binding_existing_hold(&keys, sandbox.id.as_str()) {
            rows[index].1.resources.protect(sandbox, inventory);
        }
    }

    // formal: blocked — Snapshot all held Sandbox aliases under the mutex. binding_alias_member proves exact membership across the snapshot. | binding_hold_transition::inventory_observation_updates_only_the_exact_existing_hold
    pub fn contains(&self, id: &str) -> bool {
        let holds = self.holds.lock().unwrap();
        let aliases: Vec<_> = holds
            .values()
            .flat_map(|hold| hold.resources.ids.iter().map(String::as_str))
            .collect();
        binding_alias_member(&aliases, id)
    }

    /// Retire a proven-obsolete own hold on a fresh settled read while preserving
    /// foreign alias protection, newer revisions, and unresolved Home/handle custody.
    // formal: blocked — Read the exact keyed hold under the mutex, then remove it only when binding_retirement_aliases admits its observed aliases | binding_hold_transition::retirement_preserves_foreign_and_unresolved_aliases
    pub fn retire_obsolete(&self, sandbox: &Sandbox) -> bool {
        let mut current = BindingResources::default();
        current.include_sandbox(sandbox);
        let mut holds = self.holds.lock().unwrap();
        let obsolete = holds.get(&sandbox.id).is_some_and(|hold| {
            let aliases: for<'a> fn(&'a BindingResources) -> BindingAliasSnapshot<'a> =
                |resources| BindingAliasSnapshot {
                    ids: resources.ids.iter().map(String::as_str).collect(),
                    handles: resources.handles.iter().map(String::as_str).collect(),
                    volumes: resources.volumes.iter().map(String::as_str).collect(),
                    storage_generations: resources
                        .storage_generations
                        .iter()
                        .map(String::as_str)
                        .collect(),
                    claims: resources.claims.iter().map(String::as_str).collect(),
                };
            let held = aliases(&hold.resources);
            let current = aliases(&current);
            crate::operation_rules::binding_retirement_aliases(
                sandbox.id.as_str(),
                hold.held_revision,
                sandbox.revision,
                crate::operation_rules::BindingAliases {
                    ids: &held.ids,
                    handles: &held.handles,
                    volumes: &held.volumes,
                    storage_generations: &held.storage_generations,
                    claims: &held.claims,
                },
                crate::operation_rules::BindingAliases {
                    ids: &current.ids,
                    handles: &current.handles,
                    volumes: &current.volumes,
                    storage_generations: &current.storage_generations,
                    claims: &current.claims,
                },
            )
        });
        if obsolete {
            holds.remove(&sandbox.id);
        }
        obsolete
    }

    // formal: blocked — Observe current holds under the mutex. binding_only_own_hold requires one own contribution and rejects foreign aliases. | binding_hold_transition::own_manual_hold_refuses_foreign_references
    pub fn has_own_hold_only(&self, id: &SandboxId) -> bool {
        self.only_own_hold_matching(id, false)
    }

    // formal: blocked — Observe current holds under the mutex. binding_only_own_hold requires exact revision churn for manual access. | binding_hold_transition::own_manual_hold_refuses_foreign_references
    pub fn allows_manual_update(&self, id: &SandboxId) -> bool {
        self.only_own_hold_matching(id, true)
    }

    // formal: blocked — Snapshot every actual held key, ID and retry state under the mutex for binding_only_own_hold. | binding_hold_transition::own_manual_hold_refuses_foreign_references
    fn only_own_hold_matching(&self, id: &SandboxId, manual_update: bool) -> bool {
        let holds = self.holds.lock().unwrap();
        let observed: Vec<_> = holds
            .iter()
            .map(|(key, hold)| {
                let ids: Vec<_> = hold.resources.ids.iter().map(String::as_str).collect();
                (key, hold, ids)
            })
            .collect();
        let facts: Vec<_> = observed
            .iter()
            .map(
                |(key, hold, ids)| crate::operation_rules::BindingHoldIdentity {
                    key: key.as_str(),
                    ids,
                    reason: hold.reason,
                    revision_churn: hold.revision_churn,
                },
            )
            .collect();
        crate::operation_rules::binding_only_own_hold(&facts, id.as_str(), manual_update)
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn protects_runtime(&self, r: &RuntimeObservation) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|h| h.resources.protects_runtime(r))
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn protects_home(&self, h: &HomeVolumeAttachment) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|hold| hold.resources.protects_home(h))
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn protects_claim(&self, c: &NativePoolClaim) -> bool {
        self.holds
            .lock()
            .unwrap()
            .values()
            .any(|h| h.resources.protects_claim(c))
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn failed(&self, id: &SandboxId, reason: &'static str) {
        self.record_failure(id, reason, false);
    }

    // formal: blocked — Mutex protected hold metadata and Instant retry deadline use the proved attempt-based delay | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    fn record_failure(&self, id: &SandboxId, reason: &'static str, revision_churn: bool) {
        let mut holds = self.holds.lock().unwrap();
        let hold = holds
            .get_mut(id)
            .expect("attempt retains protection until success");
        let seconds = crate::operation_rules::binding_retry(hold.attempts);
        hold.ready_at = Instant::now() + Duration::from_secs(seconds);
        hold.reason = reason;
        hold.revision_churn = revision_churn;
        if let Some(diagnostic) = &mut hold.diagnostic {
            diagnostic.first_held_at.get_or_insert_with(SystemTime::now);
            diagnostic.retrying = false;
        }
    }

    // formal: no decision — Retain reference for hold report on drop
    pub fn report_on_drop(&self) -> ReportOnDrop<'_> {
        ReportOnDrop(self)
    }

    // formal: blocked — One policy sample followed by exact hold count and diagnostic metrics effects | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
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
                tracing::info!(target: "cma::sandbox::reconciliation::binding_holds", parent: None, reason, held_bindings = count, "sandbox binding holds");
            }
        }
        tracing::info!(target: "cma::sandbox::reconciliation::binding_holds", parent: None, held_bindings = holds.len(), "sandbox binding hold summary");
        let enabled = self.runtime_policy.get().map_or_else(
            || self.metrics_enabled.load(Ordering::Relaxed),
            |policy| policy(),
        );
        metrics::gauge!("cma_sandbox_binding_holds_metrics_available").set(if enabled {
            1.0
        } else {
            0.0
        });
        if enabled {
            metrics::gauge!("cma_sandbox_binding_holds_local").set(holds.len() as f64);
        }
    }
}

pub struct BindingAttempt<'a> {
    holds: &'a BindingHolds,
    id: SandboxId,
    complete: bool,
}

impl BindingAttempt<'_> {
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn observe(&self, sandbox: &Sandbox, inventory: &[RuntimeObservation]) {
        self.holds
            .holds
            .lock()
            .unwrap()
            .get_mut(&self.id)
            .unwrap()
            .resources
            .protect(sandbox, inventory);
    }
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn complete(mut self) {
        self.holds.holds.lock().unwrap().remove(&self.id);
        self.complete = true;
    }

    /// Retain protection after a durable CAS race. This is retryable and is
    /// reported separately from cancellation of the sweep operation.
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn raced(mut self) {
        self.holds.failed(&self.id, "raced");
        self.complete = true;
    }

    /// Retain protection after repeated durable revision churn on an unchanged
    /// binding, while still allowing bounded manual update admission on fresh
    /// authority.
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn revision_raced(mut self) {
        self.holds.record_failure(&self.id, "raced", true);
        self.complete = true;
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn refused(mut self) {
        self.holds.failed(&self.id, "refused");
        self.complete = true;
    }

    /// Retain protection after a transient runtime failure at startup. The
    /// background sweep retries it with fresh reads under the same fences.
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn unavailable(mut self) {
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
    // formal: blocked — Retain local hold on cancellation with the existing retry delay | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    fn drop(&mut self) {
        if !self.complete {
            // Includes outer cancellation and timeout. No lease or pending I/O
            // survives the attempt, and the delay starts at completion/drop.
            self.holds.failed(&self.id, "cancelled");
        }
    }
}

/// Emit hold counts even when the total-work budget cancels the sweep future.
pub struct ReportOnDrop<'a>(&'a BindingHolds);
impl Drop for ReportOnDrop<'_> {
    // formal: blocked — Emit local hold counts on drop | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    fn drop(&mut self) {
        self.0.report();
    }
}

impl BindingHolds {
    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn sample(&self) -> BindingHoldSample {
        let holds = self.holds.lock().unwrap();
        let wall = SystemTime::now();
        let now = Instant::now();
        let mut sample = BindingHoldSample {
            observed_at: layer2_core::rfc3339_at(wall),
            truncated: holds.len() > MAX_HOLDS_PER_REPORTER,
            holds: Vec::new(),
        };
        for (id, hold) in holds.iter().take(MAX_HOLDS_PER_REPORTER) {
            let Some(diagnostic) = &hold.diagnostic else {
                continue;
            };
            let Some(first_held_at) = diagnostic.first_held_at else {
                continue;
            };
            let Some(owner) = &diagnostic.owner else {
                sample.truncated = true;
                continue;
            };
            if !crate::retry_rules::diagnostic_identity(
                id.as_str().len(),
                256,
                !id.as_str().chars().any(char::is_control),
            ) {
                sample.truncated = true;
                continue;
            }
            use crate::retry_rules::HoldSampleReason;
            let reason = match crate::retry_rules::hold_sample_reason(hold.reason) {
                Some(HoldSampleReason::Unavailable) => HoldReason::Unavailable,
                Some(HoldSampleReason::Raced) => HoldReason::Raced,
                Some(HoldSampleReason::Cancelled) => HoldReason::Cancelled,
                Some(HoldSampleReason::Deadline) => HoldReason::Deadline,
                Some(HoldSampleReason::Corrupt) => HoldReason::Corrupt,
                Some(HoldSampleReason::Conflict) => HoldReason::Conflict,
                Some(HoldSampleReason::Refused) => HoldReason::Refused,
                None => {
                    sample.truncated = true;
                    continue;
                }
            };
            sample.holds.push(BindingHold {
                sandbox_id: id.clone(),
                owner: owner.clone(),
                reason,
                phase: if diagnostic.retrying {
                    HoldPhase::Retrying
                } else {
                    HoldPhase::Deferred
                },
                first_held_at: layer2_core::rfc3339_at(first_held_at),
                attempts: hold.attempts,
                retry_not_before: if diagnostic.retrying {
                    None
                } else {
                    wall.checked_add(hold.ready_at.saturating_duration_since(now))
                        .map(layer2_core::rfc3339_at)
                },
                adapter_error_class: diagnostic
                    .adapter_unavailable
                    .then_some(AdapterFailureClass::Unavailable),
            });
        }
        sample
    }
}
