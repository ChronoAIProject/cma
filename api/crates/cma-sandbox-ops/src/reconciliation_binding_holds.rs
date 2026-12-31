//! Process-local scheduling only. Holds add protection; they never grant authority.
use crate::operation_rules::{
    binding_alias_member, binding_attempt_effect, binding_authority_population,
    binding_diagnostic_owner, binding_existing_hold, binding_hold_gauge_report,
    binding_hold_reason_report, binding_hold_sample_decision, binding_hold_sample_selection,
    binding_hold_sample_time, binding_hold_sample_window, binding_reference_protection,
    BindingAttemptEffect, BindingAttemptFinish, BindingAuthorityAlias, BindingAuthorityHome,
    BindingAuthoritySandbox, BindingHoldSampleFacts, BindingHoldSampleTime,
    BindingProtectionRequest, BINDING_HOLD_SAMPLE_LIMIT,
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

const _: () = assert!(BINDING_HOLD_SAMPLE_LIMIT == MAX_HOLDS_PER_REPORTER);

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

impl BindingAliasSnapshot<'_> {
    // formal: no decision — Borrow each alias category from the snapshot.
    fn view(&self) -> crate::operation_rules::BindingAliases<'_> {
        crate::operation_rules::BindingAliases {
            ids: &self.ids,
            handles: &self.handles,
            volumes: &self.volumes,
            storage_generations: &self.storage_generations,
            claims: &self.claims,
        }
    }
}

struct Diagnostic {
    owner: Option<SubjectId>,
    first_held_at: Option<SystemTime>,
    retrying: bool,
    adapter_unavailable: bool,
}

impl BindingResources {
    // formal: no decision — Borrow every resource alias for a locked snapshot.
    fn alias_snapshot(&self) -> BindingAliasSnapshot<'_> {
        BindingAliasSnapshot {
            ids: self.ids.iter().map(String::as_str).collect(),
            handles: self.handles.iter().map(String::as_str).collect(),
            volumes: self.volumes.iter().map(String::as_str).collect(),
            storage_generations: self
                .storage_generations
                .iter()
                .map(String::as_str)
                .collect(),
            claims: self.claims.iter().map(String::as_str).collect(),
        }
    }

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

    // formal: blocked — Lock, clock sample and retained resource refresh. binding_hold_begin supplies revision, retry count and diagnostic state. | binding_hold_transition::retry_retains_the_first_diagnostic_time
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
                    owner: binding_diagnostic_owner(sandbox.owner.as_str())
                        .then(|| sandbox.owner.clone()),
                    first_held_at: None,
                    retrying: false,
                    adapter_unavailable: false,
                }),
        });
        hold.resources.protect(sandbox, inventory);
        let elapsed = Instant::now().checked_duration_since(hold.ready_at);
        let (progress, admitted) = crate::operation_rules::binding_hold_begin(
            crate::operation_rules::BindingHoldProgress {
                revision: hold.held_revision,
                attempts: hold.attempts,
                churn: hold.revision_churn,
                retrying: hold
                    .diagnostic
                    .as_ref()
                    .map(|diagnostic| diagnostic.retrying),
            },
            sandbox.revision,
            elapsed.map(|elapsed| elapsed.as_nanos()),
        );
        hold.held_revision = progress.revision;
        hold.attempts = progress.attempts;
        hold.revision_churn = progress.churn;
        if let Some((diagnostic, retrying)) = hold.diagnostic.as_mut().zip(progress.retrying) {
            diagnostic.retrying = retrying;
        }
        if !admitted {
            return None;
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
            let held = hold.resources.alias_snapshot();
            let current = current.alias_snapshot();
            crate::operation_rules::binding_retirement_aliases(
                sandbox.id.as_str(),
                hold.held_revision,
                sandbox.revision,
                held.view(),
                current.view(),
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

    // formal: core — Borrow the actual requested Runtime identity for the exact locked alias decision | operation_rules::binding_reference_protection
    pub fn protects_runtime(&self, runtime: &RuntimeObservation) -> bool {
        self.protects_reference(BindingProtectionRequest::Runtime {
            sandbox: &runtime.sandbox_id,
            handle: runtime.handle.as_str(),
        })
    }

    // formal: core — Borrow the actual requested Home authority for the exact locked alias decision | operation_rules::binding_reference_protection
    pub fn protects_home(&self, home: &HomeVolumeAttachment) -> bool {
        self.protects_reference(BindingProtectionRequest::Home {
            sandbox: &home.request.sandbox_id,
            volume: &home.request.volume_id,
            storage_generation: &home.receipt.storage_generation,
            claim: home
                .receipt
                .native_authority
                .as_ref()
                .map(|origin| origin.claim.uid.as_str()),
        })
    }

    // formal: core — Borrow the actual native claim authority for the exact locked alias decision | operation_rules::binding_reference_protection
    pub fn protects_claim(&self, claim: &NativePoolClaim) -> bool {
        self.protects_reference(BindingProtectionRequest::Claim {
            sandbox: &claim.request.home.sandbox_id,
            volume: &claim.request.home.volume_id,
            claim: &claim.uid,
        })
    }

    // formal: blocked — Lock the complete hold set and pass unfiltered aliases to binding_reference_protection | binding_hold_transition::only_exact_held_resource_aliases_remain_protected
    fn protects_reference(&self, request: BindingProtectionRequest<'_>) -> bool {
        let holds = self.holds.lock().unwrap();
        let observed: Vec<_> = holds
            .values()
            .map(|hold| hold.resources.alias_snapshot())
            .collect();
        let exact: Vec<_> = observed.iter().map(BindingAliasSnapshot::view).collect();
        binding_reference_protection(&exact, request)
    }

    // formal: blocked — Legacy runtime/home/claim identity sets and local Mutex protected alias retention | funding_reconciliation::hold_retry_is_durable_locally_until_exact_attempt_resolves
    pub fn failed(&self, id: &SandboxId, reason: &'static str) {
        self.record_failure(id, reason, false);
    }

    // formal: blocked — Lock and clock sampling apply the reason, delay and diagnostic transition selected by binding_hold_failure. | binding_hold_transition::retry_retains_the_first_diagnostic_time
    fn record_failure(&self, id: &SandboxId, reason: &'static str, revision_churn: bool) {
        let mut holds = self.holds.lock().unwrap();
        let hold = holds
            .get_mut(id)
            .expect("attempt retains protection until success");
        let failure = crate::operation_rules::binding_hold_failure(
            hold.attempts,
            reason,
            revision_churn,
            hold.diagnostic
                .as_ref()
                .map(|diagnostic| diagnostic.first_held_at.is_some()),
        );
        hold.ready_at = Instant::now() + Duration::from_secs(failure.delay_seconds);
        hold.reason = failure.reason;
        hold.revision_churn = failure.churn;
        if let Some((diagnostic, (sample_first, retrying))) =
            hold.diagnostic.as_mut().zip(failure.diagnostics)
        {
            if sample_first {
                diagnostic.first_held_at = Some(SystemTime::now());
            }
            diagnostic.retrying = retrying;
        }
    }

    // formal: no decision — Retain reference for hold report on drop
    pub fn report_on_drop(&self) -> ReportOnDrop<'_> {
        ReportOnDrop(self)
    }

    // formal: blocked — The mutex and policy callback supply observations for binding_hold_reason_report and binding_hold_gauge_report. Tracing and metrics publish their outputs. | binding_hold_transition::report_samples_policy_once_and_emits_exact_counts
    fn report(&self) {
        let holds = self.holds.lock().unwrap();
        let reasons: Vec<_> = holds.values().map(|hold| hold.reason).collect();
        for (reason, count) in binding_hold_reason_report(&reasons) {
            if let Some(count) = count {
                tracing::info!(target: "cma::sandbox::reconciliation::binding_holds", parent: None, reason, held_bindings = count, "sandbox binding holds");
            }
        }
        tracing::info!(target: "cma::sandbox::reconciliation::binding_holds", parent: None, held_bindings = holds.len(), "sandbox binding hold summary");
        let configured = self.runtime_policy.get().map(|policy| policy());
        let fallback = self.metrics_enabled.load(Ordering::Relaxed);
        let (available, local) = binding_hold_gauge_report(configured, fallback, holds.len());
        metrics::gauge!("cma_sandbox_binding_holds_metrics_available").set(f64::from(available));
        if let Some(count) = local {
            metrics::gauge!("cma_sandbox_binding_holds_local").set(count as f64);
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
    // formal: core — Dispatch the exact finish variant through binding_attempt_effect. | operation_rules::binding_attempt_effect
    pub fn complete(self) {
        self.finish(BindingAttemptFinish::Complete);
    }

    /// Retain protection after a durable CAS race.
    // formal: core — Dispatch the exact finish variant through binding_attempt_effect. | operation_rules::binding_attempt_effect
    pub fn raced(self) {
        self.finish(BindingAttemptFinish::Raced);
    }

    /// Keep protection after repeated revision churn while permitting the
    /// bounded manual update path on fresh authority.
    // formal: core — Dispatch the exact finish variant through binding_attempt_effect. | operation_rules::binding_attempt_effect
    pub fn revision_raced(self) {
        self.finish(BindingAttemptFinish::RevisionRaced);
    }

    // formal: core — Dispatch the exact finish variant through binding_attempt_effect. | operation_rules::binding_attempt_effect
    pub fn refused(self) {
        self.finish(BindingAttemptFinish::Refused);
    }

    /// Retain protection after a transient runtime failure at startup.
    // formal: core — Dispatch the exact finish variant through binding_attempt_effect. | operation_rules::binding_attempt_effect
    pub fn unavailable(self) {
        self.finish(BindingAttemptFinish::Unavailable);
    }

    // formal: core — Apply the exact binding_attempt_effect and mark the finished attempt for Drop. | operation_rules::binding_attempt_effect
    fn finish(mut self, finish: BindingAttemptFinish) {
        self.apply(binding_attempt_effect(finish));
        self.complete = true;
    }

    // formal: blocked — Use the exact attempt key and perform the mutex, clock and diagnostic effects chosen by binding_attempt_effect. | binding_hold_transition::completion_preserves_other_holds_and_cancellation_is_reported_once
    fn apply(&self, effect: BindingAttemptEffect) {
        match effect {
            BindingAttemptEffect::Remove => {
                self.holds.holds.lock().unwrap().remove(&self.id);
            }
            BindingAttemptEffect::Keep {
                reason,
                churn,
                mark_unavailable,
            } => {
                self.holds.record_failure(&self.id, reason, churn);
                if mark_unavailable {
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
                }
            }
            BindingAttemptEffect::None => {}
        }
    }
}

impl Drop for BindingAttempt<'_> {
    // formal: blocked — binding_attempt_effect selects the cancellation write only for an incomplete drop. | binding_hold_transition::completion_preserves_other_holds_and_cancellation_is_reported_once
    fn drop(&mut self) {
        self.apply(binding_attempt_effect(BindingAttemptFinish::Drop {
            completed: self.complete,
        }));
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
    // formal: blocked — Lock and clock observations feed binding_hold_sample_window, binding_hold_sample_decision, binding_hold_sample_selection and binding_hold_sample_time, followed by timestamp rendering | binding_hold_transition::diagnostic_sample_caps_input_before_filtering
    pub fn sample(&self) -> BindingHoldSample {
        let holds = self.holds.lock().unwrap();
        let wall = SystemTime::now();
        let now = Instant::now();
        let (limit, input_truncated) = binding_hold_sample_window(holds.len());
        let observed: Vec<_> = holds.iter().take(limit).collect();
        let decisions: Vec<_> = observed
            .iter()
            .map(|(id, hold)| {
                binding_hold_sample_decision(
                    id.as_str(),
                    hold.reason,
                    hold.diagnostic
                        .as_ref()
                        .map(|diagnostic| BindingHoldSampleFacts {
                            first_seen: diagnostic.first_held_at.is_some(),
                            owner_present: diagnostic.owner.is_some(),
                            retrying: diagnostic.retrying,
                            adapter_unavailable: diagnostic.adapter_unavailable,
                        }),
                )
            })
            .collect();
        let (selected, truncated) = binding_hold_sample_selection(&decisions, input_truncated);
        let holds = selected
            .into_iter()
            .map(|(index, planned)| {
                let (id, hold) = observed[index];
                let diagnostic = hold.diagnostic.as_ref().expect("selected diagnostic");
                let first_held_at = diagnostic
                    .first_held_at
                    .expect("selected first observation");
                let owner = diagnostic.owner.as_ref().expect("selected owner");
                use crate::retry_rules::HoldSampleReason;
                let reason = match planned.reason {
                    HoldSampleReason::Unavailable => HoldReason::Unavailable,
                    HoldSampleReason::Raced => HoldReason::Raced,
                    HoldSampleReason::Cancelled => HoldReason::Cancelled,
                    HoldSampleReason::Deadline => HoldReason::Deadline,
                    HoldSampleReason::Corrupt => HoldReason::Corrupt,
                    HoldSampleReason::Conflict => HoldReason::Conflict,
                    HoldSampleReason::Refused => HoldReason::Refused,
                };
                let (phase, retry_not_before) = match binding_hold_sample_time(
                    planned.retrying,
                    hold.ready_at.saturating_duration_since(now),
                ) {
                    BindingHoldSampleTime::Retrying => (HoldPhase::Retrying, None),
                    BindingHoldSampleTime::Deferred(delay) => (
                        HoldPhase::Deferred,
                        wall.checked_add(delay).map(layer2_core::rfc3339_at),
                    ),
                };
                BindingHold {
                    sandbox_id: id.clone(),
                    owner: owner.clone(),
                    reason,
                    phase,
                    first_held_at: layer2_core::rfc3339_at(first_held_at),
                    attempts: hold.attempts,
                    retry_not_before,
                    adapter_error_class: planned
                        .adapter_unavailable
                        .then_some(AdapterFailureClass::Unavailable),
                }
            })
            .collect();
        BindingHoldSample {
            observed_at: layer2_core::rfc3339_at(wall),
            truncated,
            holds,
        }
    }
}
