use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    rules::{self, InstallationUpdate, Observation, RevisionRefusal},
    ContractError, Freshness, Mutex, Projection, RegistryV1, RuntimeSwitchKey, Scope,
    SnapshotVersion, SwitchValues, ValidatedSnapshot,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("duration_spec.rs");

const _: () = assert!(
    RuntimeSwitchKey::ALL[rules::OUTBOUND_SWITCH] as isize
        == RuntimeSwitchKey::OutboundMessages as isize
);

// formal: core — Convert exact nanosecond counts and rebuild the bounded Duration. | rules::add_age
fn add_ages(source_age: Duration, elapsed: Duration) -> Duration {
    duration_from_bounded_nanos(rules::add_age(source_age.as_nanos(), elapsed.as_nanos()))
}

// formal: core — Construct the standard Duration from the exact seconds and nanosecond remainder. | state::duration_parts
fn duration_from_bounded_nanos(nanos: u128) -> Duration {
    let (seconds, subsecond) = duration_parts(nanos);
    Duration::new(seconds, subsecond)
}

// Rule — Use the unique whole-second and subsecond representation of the input.
#[cfg_attr(verus_keep_ghost, verus_spec(parts =>
    requires nanos <= rules::MAX_DURATION_NANOS,
    ensures exact_duration_parts(nanos, parts),
))]
pub fn duration_parts(nanos: u128) -> (u64, u32) {
    (
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceMode {
    Environment,
    Platform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallResult {
    Installed,
    Refreshed,
    MarkedStale,
    Unchanged,
}

#[derive(Clone)]
struct Loaded {
    snapshot: Arc<ValidatedSnapshot>,
    observed_at: Instant,
    source_age: Duration,
    stale: bool,
}

impl Loaded {
    // formal: core — Add elapsed monotonic time with zero elapsed on a backwards observation. | rules::add_age
    fn age(&self, now: Instant) -> Duration {
        add_ages(
            self.source_age,
            now.saturating_duration_since(self.observed_at),
        )
    }
}

enum State {
    Environment(Arc<SwitchValues>),
    Platform(Option<Arc<Loaded>>),
}

pub struct SnapshotCell {
    scope: Scope,
    defaults: Arc<SwitchValues>,
    state: Mutex<State>,
}

/// Consumers capture one policy per operation. Time is supplied by the caller
/// so transport adapters and tests share the same age calculation.
pub trait RuntimePolicyReader: Send + Sync {
    fn for_operation(&self, now: Instant) -> OperationPolicy;
}

enum Captured {
    Values(Arc<SwitchValues>),
    Loaded(Arc<Loaded>),
}

pub struct OperationPolicy {
    source: SourceMode,
    freshness: Freshness,
    source_age: Option<Duration>,
    captured: Captured,
}

impl OperationPolicy {
    // formal: no decision — Return the stored source field unchanged.
    pub fn source(&self) -> SourceMode {
        self.source
    }

    // formal: no decision — Return the stored freshness field unchanged.
    pub fn freshness(&self) -> Freshness {
        self.freshness
    }

    // formal: no decision — Return the stored source age field unchanged.
    pub fn source_age(&self) -> Option<Duration> {
        self.source_age
    }

    // formal: blocked — Select a version only from the captured installed snapshot. | Arc dereference | Dereferencing Arc<Loaded> crosses the retained snapshot boundary. Selection over Captured still needs a direct contract. | registry_membership_and_retired_visibility
    pub fn version(&self) -> Option<&SnapshotVersion> {
        match &self.captured {
            Captured::Values(_) => None,
            Captured::Loaded(loaded) => Some(loaded.snapshot.version()),
        }
    }

    /// Effective values for display or the original strategy. For new external
    /// writes use `allows_new_outbound`, which also checks authority age.
    // formal: blocked — Borrow the values from the matching captured variant. | Arc dereference | Arc<SwitchValues> and Arc<Loaded> carry the two sources. The choice over Captured still needs a direct contract. | registry_membership_and_retired_visibility
    pub fn values(&self) -> &SwitchValues {
        match &self.captured {
            Captured::Values(values) => values,
            Captured::Loaded(loaded) => loaded.snapshot.values(),
        }
    }

    // formal: core — Skip the value lookup for a retired key. | registry::RuntimeSwitchKey::active
    pub fn enabled(&self, key: RuntimeSwitchKey) -> Option<bool> {
        if key.active() {
            self.values().get(key)
        } else {
            None
        }
    }

    // formal: core — Use the captured outbound switch, source mode and exact authority age to admit outbound writes. | rules::allows_captured_outbound
    pub fn allows_new_outbound(&self) -> bool {
        rules::allows_captured_outbound(
            |index| {
                RuntimeSwitchKey::ALL
                    .get(index)
                    .and_then(|key| self.enabled(*key))
            },
            self.source == SourceMode::Environment,
            self.source_age.map(|age| age.as_nanos()),
        )
    }
}

impl SnapshotCell {
    // formal: core — Require a complete current registry before constructing environment policy. | rules::valid_key_set
    pub fn environment(scope: Scope, values: SwitchValues) -> Result<Self, ContractError> {
        values.require_complete(scope)?;
        Ok(Self {
            scope,
            defaults: Arc::new(RegistryV1::defaults(scope)),
            state: Mutex::new(State::Environment(Arc::new(values))),
        })
    }

    // formal: blocked — Select scoped defaults and initialize an empty mutex-protected platform cell. | Arc::new and Mutex::new | The synchronizing constructors are library calls. RegistryV1::defaults derives the defaults from the checked key metadata and scope rule. | registry_membership_and_retired_visibility
    pub fn platform(scope: Scope) -> Self {
        Self {
            scope,
            defaults: Arc::new(RegistryV1::defaults(scope)),
            state: Mutex::new(State::Platform(None)),
        }
    }

    // formal: core — Submit an unmarked observation to the guarded installation path. | rules::compare_installation
    pub fn install(
        &self,
        snapshot: ValidatedSnapshot,
        now: Instant,
        source_age: Duration,
    ) -> Result<InstallResult, ContractError> {
        self.install_observed(snapshot, now, source_age, false)
    }

    // formal: core — Validate the projection and install it with the exact wire age and round-trip observation. | rules::projection_observation
    pub fn install_projection(
        &self,
        projection: Projection,
        now: Instant,
        round_trip: Duration,
    ) -> Result<InstallResult, ContractError> {
        let observation = rules::projection_observation(
            projection.source_age_ms,
            round_trip.as_nanos(),
            projection.stale,
        );
        self.install_observed(
            projection.into_snapshot()?,
            now,
            duration_from_bounded_nanos(observation.age),
            observation.stale,
        )
    }

    // formal: core — Check scope and mode, then compare and apply the installation under one state guard. | rules::compare_installation
    fn install_observed(
        &self,
        snapshot: ValidatedSnapshot,
        now: Instant,
        source_age: Duration,
        stale: bool,
    ) -> Result<InstallResult, ContractError> {
        if self.scope != snapshot.scope() {
            return Err(ContractError::InvalidScope);
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let State::Platform(loaded) = &mut *state else {
            return Err(ContractError::Environment);
        };
        let decision = match loaded {
            None => InstallResult::Installed,
            Some(current) => {
                let installed = current.snapshot.installation_view();
                let offered = snapshot.installation_view();
                // The earlier observation is the common zero for these offsets.
                let (installed_at, offered_at) =
                    match now.checked_duration_since(current.observed_at) {
                        Some(elapsed) => (0, elapsed.as_nanos()),
                        None => (current.observed_at.duration_since(now).as_nanos(), 0),
                    };
                rules::compare_installation(
                    &installed,
                    &offered,
                    installed_at,
                    offered_at,
                    Observation {
                        age: current.source_age.as_nanos(),
                        stale: current.stale,
                    },
                    Observation {
                        age: source_age.as_nanos(),
                        stale,
                    },
                )
                .map_err(|refusal| match refusal {
                    RevisionRefusal::EpochMismatch => ContractError::EpochMismatch,
                    RevisionRefusal::OlderRevision => ContractError::OlderRevision,
                    RevisionRefusal::RevisionMismatch => ContractError::RevisionMismatch,
                })?
            }
        };
        match rules::plan_installation_update(decision, snapshot, now, source_age, stale) {
            InstallationUpdate::Replace {
                snapshot,
                observed_at,
                source_age,
                stale,
            } => {
                *loaded = Some(Arc::new(Loaded {
                    snapshot: Arc::new(snapshot),
                    observed_at,
                    source_age,
                    stale,
                }));
            }
            InstallationUpdate::MarkStale => {
                // An equally old or older failure changes freshness and retains age.
                if let Some(current) = loaded {
                    Arc::make_mut(current).stale = true;
                }
            }
            InstallationUpdate::Keep => {}
        }
        Ok(decision)
    }

    // formal: core — Apply an unconditional failure to a loaded platform snapshot. | rules::should_mark_stale
    pub fn mark_stale(&self) {
        self.mark_stale_if(None);
    }

    /// A failed read that started before a newer authority observation
    /// must leave that observation's freshness intact.
    // formal: core — Apply a failure only if the installed authority observation permits marking. | rules::should_mark_stale
    pub fn mark_stale_since(&self, read_started: Instant) {
        self.mark_stale_if(Some(read_started));
    }

    // formal: core — Compare the failure with the authority under the same guard that applies the stale mark. | rules::should_mark_stale
    fn mark_stale_if(&self, read_started: Option<Instant>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let State::Platform(Some(loaded)) = &mut *state else {
            return;
        };
        let authority_order = read_started.and_then(|read_started| {
            loaded
                .observed_at
                .checked_sub(loaded.source_age)
                .map(|authority_at| authority_at.cmp(&read_started) as i8)
        });
        if rules::should_mark_stale(loaded.stale, authority_order) {
            Arc::make_mut(loaded).stale = true;
        }
    }

    /// Clone the installed Arc before building the projection and hashing.
    // formal: core — Project one captured snapshot with its computed authority age and stale status. | rules::is_stale
    pub fn event_gateway_projection(&self, now: Instant) -> Option<Projection> {
        let loaded = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            match &*state {
                State::Platform(Some(loaded)) if rules::projection_source(self.scope as isize) => {
                    loaded.clone()
                }
                _ => return None,
            }
        };
        let age = loaded.age(now);
        let stale = rules::is_stale(loaded.stale, age.as_nanos());
        loaded.snapshot.project(age, stale).ok()
    }
}

impl RuntimePolicyReader for SnapshotCell {
    // formal: core — Capture one immutable snapshot and compute its freshness at the supplied time. | rules::is_stale
    fn for_operation(&self, now: Instant) -> OperationPolicy {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match &*state {
            State::Environment(values) => OperationPolicy {
                source: SourceMode::Environment,
                freshness: Freshness::Environment,
                source_age: None,
                captured: Captured::Values(values.clone()),
            },
            State::Platform(None) => OperationPolicy {
                source: SourceMode::Platform,
                freshness: Freshness::ColdFallback,
                source_age: None,
                captured: Captured::Values(self.defaults.clone()),
            },
            State::Platform(Some(loaded)) => {
                let age = loaded.age(now);
                OperationPolicy {
                    source: SourceMode::Platform,
                    freshness: if rules::is_stale(loaded.stale, age.as_nanos()) {
                        Freshness::Stale
                    } else {
                        Freshness::Fresh
                    },
                    source_age: Some(age),
                    captured: Captured::Loaded(loaded.clone()),
                }
            }
        }
    }
}
