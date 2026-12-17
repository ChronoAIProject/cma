use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    ContractError, Freshness, Projection, RegistryV1, RuntimeSwitchKey, Scope, SnapshotVersion,
    SwitchValues, ValidatedSnapshot,
};

const OUTBOUND_MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceMode {
    Environment,
    Platform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    fn age(&self, now: Instant) -> Duration {
        self.source_age
            .saturating_add(now.saturating_duration_since(self.observed_at))
    }

    fn is_stale(&self, now: Instant) -> bool {
        self.stale || self.age(now) > OUTBOUND_MAX_AGE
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
    pub fn source(&self) -> SourceMode {
        self.source
    }

    pub fn freshness(&self) -> Freshness {
        self.freshness
    }

    pub fn source_age(&self) -> Option<Duration> {
        self.source_age
    }

    pub fn version(&self) -> Option<&SnapshotVersion> {
        match &self.captured {
            Captured::Values(_) => None,
            Captured::Loaded(loaded) => Some(loaded.snapshot.version()),
        }
    }

    /// Effective values for display or the original strategy. For new external
    /// writes use `allows_new_outbound`, which also checks authority age.
    pub fn values(&self) -> &SwitchValues {
        match &self.captured {
            Captured::Values(values) => values,
            Captured::Loaded(loaded) => loaded.snapshot.values(),
        }
    }

    pub fn enabled(&self, key: RuntimeSwitchKey) -> Option<bool> {
        key.active().then(|| self.values().get(key)).flatten()
    }

    pub fn allows_new_outbound(&self) -> bool {
        self.enabled(RuntimeSwitchKey::OutboundMessages) == Some(true)
            && (self.source == SourceMode::Environment
                || self.source_age.is_some_and(|age| age <= OUTBOUND_MAX_AGE))
    }
}

impl SnapshotCell {
    pub fn environment(scope: Scope, values: SwitchValues) -> Result<Self, ContractError> {
        values.require_complete(scope)?;
        Ok(Self {
            scope,
            defaults: Arc::new(RegistryV1::defaults(scope)),
            state: Mutex::new(State::Environment(Arc::new(values))),
        })
    }

    pub fn platform(scope: Scope) -> Self {
        Self {
            scope,
            defaults: Arc::new(RegistryV1::defaults(scope)),
            state: Mutex::new(State::Platform(None)),
        }
    }

    pub fn install(
        &self,
        snapshot: ValidatedSnapshot,
        now: Instant,
        source_age: Duration,
    ) -> Result<InstallResult, ContractError> {
        self.install_observed(snapshot, now, source_age, false)
    }

    pub fn install_projection(
        &self,
        projection: Projection,
        now: Instant,
        round_trip: Duration,
    ) -> Result<InstallResult, ContractError> {
        let age = Duration::from_millis(projection.source_age_ms).saturating_add(round_trip);
        let stale = projection.stale;
        self.install_observed(projection.into_snapshot()?, now, age, stale)
    }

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
        let mut installed = InstallResult::Installed;
        if let Some(current) = loaded {
            let previous = current.snapshot.version();
            let next = snapshot.version();
            if previous.epoch != next.epoch {
                return Err(ContractError::EpochMismatch);
            }
            if previous.revision > next.revision {
                return Err(ContractError::OlderRevision);
            }
            if previous.revision == next.revision {
                if *current.snapshot != snapshot {
                    return Err(ContractError::RevisionMismatch);
                }
                if now < current.observed_at {
                    return Ok(InstallResult::Unchanged);
                }
                if source_age >= current.age(now) {
                    // A source failure can arrive with the same authority
                    // timestamp. Keep the previous age and publish the failure.
                    if stale && !current.stale {
                        Arc::make_mut(current).stale = true;
                        return Ok(InstallResult::MarkedStale);
                    }
                    return Ok(InstallResult::Unchanged);
                }
                installed = InstallResult::Refreshed;
            }
        }
        *loaded = Some(Arc::new(Loaded {
            snapshot: Arc::new(snapshot),
            observed_at: now,
            source_age,
            stale,
        }));
        Ok(installed)
    }

    pub fn mark_stale(&self) {
        self.mark_stale_if(|_| true);
    }

    /// A failed read that started before a newer authority observation
    /// must leave that observation's freshness intact.
    pub fn mark_stale_since(&self, read_started: Instant) {
        self.mark_stale_if(|loaded| {
            loaded
                .observed_at
                .checked_sub(loaded.source_age)
                .is_none_or(|observed_since| observed_since <= read_started)
        });
    }

    fn mark_stale_if(&self, should_mark: impl FnOnce(&Loaded) -> bool) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let State::Platform(Some(loaded)) = &mut *state {
            if !loaded.stale && should_mark(loaded) {
                Arc::make_mut(loaded).stale = true;
            }
        }
    }

    /// Clone the installed Arc before building the projection and hashing.
    pub fn event_gateway_projection(&self, now: Instant) -> Option<Projection> {
        let loaded = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            match &*state {
                State::Platform(Some(loaded)) if self.scope == Scope::AgentManager => {
                    loaded.clone()
                }
                _ => return None,
            }
        };
        loaded
            .snapshot
            .project(loaded.age(now), loaded.is_stale(now))
            .ok()
    }
}

impl RuntimePolicyReader for SnapshotCell {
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
            State::Platform(Some(loaded)) => OperationPolicy {
                source: SourceMode::Platform,
                freshness: if loaded.is_stale(now) {
                    Freshness::Stale
                } else {
                    Freshness::Fresh
                },
                source_age: Some(loaded.age(now)),
                captured: Captured::Loaded(loaded.clone()),
            },
        }
    }
}
