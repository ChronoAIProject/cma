//! Conservative denial cache; every allow requires a fresh authority read.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use axum::{
    http::{header, Method},
    response::Response,
};
use layer2_core::{
    account_deletion::{
        subject_hash, AccountDeletionError, AccountStanding, OpeningAccountStanding,
        OwnerSessionAuthority,
    },
    resource_access::{CredentialSource, ResourceActor, ResourceOwner},
    sandbox::agent_io::CommandAuthorizationError,
    Caller, SubjectId,
};

use super::{AuthMode, AuthState, RequestAuth};

mod read_checks;
pub(super) use read_checks::ReadChecks;

const MAX_SNAPSHOT_AGE: Duration = Duration::from_secs(10);
const REFRESH_PERIOD: Duration = Duration::from_secs(1);
const MAX_POINT_READS: usize = 256;
const MAX_POINT_WAITERS: usize = 2 * MAX_POINT_READS;
const POINT_READ_BUDGET: Duration = Duration::from_secs(2);
const STALE_QUEUE_BUDGET: Duration = Duration::from_millis(500);
const MAX_CACHED_DENIALS: usize = 256;

#[async_trait::async_trait]
pub trait SnapshotSource: Send + Sync {
    async fn active_hashes(&self) -> Result<BTreeSet<String>, AccountDeletionError>;
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError>;
}

#[derive(Default)]
struct Snapshot {
    hashes: BTreeSet<String>,
    refreshed_at: Option<Instant>,
    generation: u64,
    local: BTreeMap<String, u64>,
}

impl Snapshot {
    fn fresh(&self) -> bool {
        self.refreshed_at
            .is_some_and(|at| at.elapsed() <= MAX_SNAPSHOT_AGE)
    }
}

pub struct ErasingSnapshot {
    source: Arc<dyn SnapshotSource>,
    state: RwLock<Snapshot>,
    refresh_lock: tokio::sync::Mutex<()>,
    denials: Mutex<BTreeMap<String, tokio::time::Instant>>,
    point_reads: tokio::sync::Semaphore,
    point_waiters: tokio::sync::Semaphore,
}

impl ErasingSnapshot {
    #[cfg(feature = "test-support")]
    pub fn set_fixture_snapshot_age(&self, age: Duration) {
        self.state.write().unwrap().refreshed_at = Some(Instant::now() - age);
    }

    #[cfg(feature = "test-support")]
    pub fn fixture_hashes_empty(&self) -> bool {
        self.state.read().unwrap().hashes.is_empty()
    }

    pub fn new(source: Arc<dyn SnapshotSource>) -> Self {
        Self::with_source(source)
    }
    fn with_source(source: Arc<dyn SnapshotSource>) -> Self {
        Self {
            source,
            state: RwLock::new(Snapshot::default()),
            refresh_lock: tokio::sync::Mutex::new(()),
            denials: Mutex::new(BTreeMap::new()),
            point_reads: tokio::sync::Semaphore::new(MAX_POINT_READS),
            point_waiters: tokio::sync::Semaphore::new(MAX_POINT_WAITERS),
        }
    }
    pub async fn start(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "initial account standing snapshot unavailable; using point reads");
        }
        self.spawn_refresh()
    }
    pub async fn refresh(&self) -> Result<(), AccountDeletionError> {
        let _refresh = self.refresh_lock.lock().await;
        let generation = self
            .state
            .read()
            .expect("standing snapshot lock")
            .generation;
        let mut hashes = self.source.active_hashes().await?;
        let mut state = self.state.write().expect("standing snapshot lock");
        // A query started before acceptance cannot erase the synchronous local
        // insertion made after its durable commit.
        state.local.retain(|_, inserted| *inserted > generation);
        hashes.extend(state.local.keys().cloned());
        state.hashes = hashes;
        state.refreshed_at = Some(Instant::now());
        self.denials.lock().expect("standing denial lock").clear();
        Ok(())
    }
    pub fn spawn_refresh(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let snapshot = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval_at(
                tokio::time::Instant::now() + REFRESH_PERIOD,
                REFRESH_PERIOD,
            );
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let Some(snapshot) = snapshot.upgrade() else {
                    break;
                };
                if let Err(error) = snapshot.refresh().await {
                    tracing::warn!(%error, "account standing snapshot refresh failed");
                }
            }
        })
    }
    fn snapshot_result(&self, hash: &str) -> Option<bool> {
        let state = self.state.read().expect("standing snapshot lock");
        if state.local.contains_key(hash) {
            return Some(true);
        }
        (state.fresh() && state.hashes.contains(hash)).then_some(true)
    }
    fn cached_denial(&self, hash: &str) -> bool {
        self.snapshot_result(hash) == Some(true)
            || self
                .denials
                .lock()
                .expect("standing denial lock")
                .get(hash)
                .is_some_and(|at| at.elapsed() < REFRESH_PERIOD)
    }
    async fn point_read(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        use tokio::time::{timeout_at, Instant};
        let started = Instant::now();
        let deadline = started + POINT_READ_BUDGET;
        let _permit = match self.point_reads.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                // At most two additional batches can wait inside the original
                // read budget. Dropping this future releases its queue slot.
                let _waiting = self
                    .point_waiters
                    .try_acquire()
                    .map_err(|_| AccountDeletionError::Unavailable)?;
                // Snapshot freshness affects waiting only, never authority.
                let cutoff = if self.state.read().expect("standing snapshot lock").fresh() {
                    deadline
                } else {
                    started + STALE_QUEUE_BUDGET
                };
                timeout_at(cutoff, self.point_reads.acquire())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .filter(|_| Instant::now() < cutoff)
                    .ok_or(AccountDeletionError::Unavailable)?
            }
        };
        // An invocation cannot join an older read: that read may have observed
        // absence before another replica durably accepted deletion.
        timeout_at(deadline, self.source.erasing(subject))
            .await
            .map_err(|_| AccountDeletionError::Unavailable)?
    }
    fn cache_denial(&self, hash: String) {
        let mut denials = self.denials.lock().expect("standing denial lock");
        denials.retain(|_, at| at.elapsed() < REFRESH_PERIOD);
        if denials.len() >= MAX_CACHED_DENIALS {
            denials.pop_first();
        }
        denials.insert(hash, tokio::time::Instant::now());
    }
}

#[async_trait::async_trait]
impl AccountStanding for ErasingSnapshot {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        let hash = subject_hash(subject);
        if self.cached_denial(&hash) {
            return Ok(true);
        }
        let result = self.point_read(subject).await;
        if matches!(result, Ok(true)) {
            self.cache_denial(hash.clone());
        }
        // A denial learned during this read overrides its result.
        if self.cached_denial(&hash) {
            Ok(true)
        } else {
            result
        }
    }
    async fn authoritative(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.point_read(subject).await
    }
    fn cached_denial(&self, subject: &SubjectId) -> bool {
        ErasingSnapshot::cached_denial(self, &subject_hash(subject))
    }
    fn insert_local(&self, hash: &str) {
        let mut state = self.state.write().expect("standing snapshot lock");
        state.generation = state
            .generation
            .checked_add(1)
            .expect("standing generation exhausted");
        let generation = state.generation;
        state.local.insert(hash.to_owned(), generation);
        state.hashes.insert(hash.to_owned());
    }
}

pub(super) fn allowed_while_erasing(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        (
            "GET",
            "/auth/session" | "/api/v1/account/deletion" | "/auth/logout"
        ) | ("POST", "/auth/logout")
    )
}

impl RequestAuth {
    /// Only direct service introspection proves a personal key here. Neither
    /// a forwarded identity nor a binding supplies independent account access.
    pub(super) fn account_key(&self) -> Option<(&str, Option<std::time::SystemTime>)> {
        use layer2_core::sandbox::agent_io::ApprovalOrigin;
        match (&self.credential_source, &self.approval_origin) {
            (
                CredentialSource::Independent { expires_at },
                ApprovalOrigin::AgentKey {
                    id: Some(id),
                    sha256: Some(_),
                },
            ) if self.binding.is_none() => Some((id, *expires_at)),
            _ => None,
        }
    }
}

impl AuthState {
    pub fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("standing configured before sharing auth")
            .standing = standing;
        self
    }
    /// Skip the redundant opening linearizable standing read for read-only
    /// personal `GET /api/v1/sandboxes` when the router enforces the stricter
    /// final release-fence standing check before returning any response.
    pub fn with_deferred_personal_sandbox_list_standing(
        mut self: Arc<Self>,
        enabled: bool,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("standing deferral configured before sharing auth")
            .defer_personal_sandbox_list_standing = enabled;
        self
    }
    pub fn with_account_deletion_enabled(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("deletion policy configured before sharing auth")
            .account_deletion_enabled = enabled;
        self
    }
    pub fn with_privacy_export_enabled(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("export policy configured before sharing auth")
            .privacy_export_enabled = enabled;
        self
    }
    pub(super) fn owner_session_authority(
        &self,
        request: &RequestAuth,
    ) -> Option<OwnerSessionAuthority> {
        let personal = request.binding.is_none()
            && matches!(
                request.credential_source,
                CredentialSource::Retained | CredentialSource::Independent { .. }
            )
            && match request.delegated_credential.as_deref() {
                Some(token) => {
                    !super::agent_keys::is_agent_key(token)
                        && super::bearer::permits_personal_authority(token)
                }
                None => {
                    request.credential_source == CredentialSource::Retained
                        && matches!(self.mode, AuthMode::Trusted { .. })
                }
            };
        personal.then(|| OwnerSessionAuthority::verified_personal(request.subject.clone()))
    }
    pub(super) fn session_entitlements(
        &self,
        caller: &Caller,
        authority: Option<&OwnerSessionAuthority>,
    ) -> Vec<&'static str> {
        super::entitlements::reported(caller, authority, self.account_deletion_enabled)
    }
    pub(super) fn standing_cached_denial(&self, subject: &SubjectId) -> bool {
        self.standing.cached_denial(subject)
    }

    pub(super) fn spawn_opening_standing(
        &self,
        subject: &SubjectId,
    ) -> super::identity_lifetime::DeferredStandingTask {
        let source = self.standing.clone();
        let subject = subject.clone();
        let check_source = source.clone();
        let check_subject = subject.clone();
        let task = tokio::spawn(async move {
            OpeningAccountStanding::check(&check_source, &check_subject).await
        });
        super::identity_lifetime::DeferredStandingTask::new(source, subject, task)
    }

    pub(super) async fn check_account_standing(
        &self,
        method: &Method,
        path: &str,
        matched_path: Option<&str>,
        subject: &SubjectId,
        deletion_access: bool,
        personal_sandbox_list: bool,
    ) -> Result<Option<OpeningAccountStanding>, Response> {
        if self.defer_personal_sandbox_list_standing && personal_sandbox_list {
            if self.standing.cached_denial(subject) {
                return Err(deletion_problem());
            }
            return Ok(None);
        }
        let reuse_opening = matches!(
            (method, matched_path),
            (
                &Method::GET,
                Some(
                    "/api/v1/sandboxes"
                        | "/api/v1/sandboxes/{id}"
                        | "/api/v1/workspaces/{id}"
                        | "/api/v1/agents"
                        | "/api/v1/agents/{id}/transcript"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
                        | "/api/v2/responses/{response_id}"
                        | "/api/v2/responses/{response_id}/events"
                        | "/api/v2/responses/{response_id}/output"
                        | "/api/v2/agents/{agent_id}/queued-inputs"
                        | "/api/v1/agui/events",
                ),
            ) | (
                &Method::POST,
                Some(
                    "/api/v1/agents/{id}/input"
                        | "/api/v1/agents/{id}/steer"
                        | "/api/v1/agents/{id}/interrupt"
                        | "/api/v1/agents/{id}/approvals/{request_id}",
                ),
            )
        );
        if reuse_opening {
            return match OpeningAccountStanding::check(&self.standing, subject).await {
                Ok(Some(opening)) => Ok(Some(opening)),
                Ok(None) => Err(deletion_problem()),
                Err(_) => Err(unavailable()),
            };
        }
        match self
            .account_gate(method.as_str(), path, subject, deletion_access)
            .await
        {
            Some(response) => Err(response),
            None => Ok(None),
        }
    }

    pub(super) async fn account_gate(
        &self,
        method: &str,
        path: &str,
        subject: &SubjectId,
        deletion_access: bool,
    ) -> Option<Response> {
        if path == "/api/v1/account/deletion"
            && matches!(method, "GET" | "POST")
            && !deletion_access
        {
            return Some(problem(AccountDeletionError::RequiresOwnerSession));
        }
        if allowed_while_erasing(method, path)
            || (method == "POST" && path == "/api/v1/account/deletion" && deletion_access)
        {
            return None;
        }
        let check = if matches!(method, "GET" | "HEAD") {
            self.standing_reads.check(&self.standing, subject).await
        } else {
            self.standing.erasing(subject).await
        };
        match check {
            Ok(false) => None,
            Ok(true) => Some(deletion_problem()),
            Err(_) => Some(unavailable()),
        }
    }
    pub async fn require_command_account(
        &self,
        subject: &SubjectId,
    ) -> Result<(), CommandAuthorizationError> {
        if self
            .standing
            .authoritative(subject)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(())
    }
    pub(super) async fn require_actor_owner_accounts(
        &self,
        actor: &ResourceActor,
        owner: &ResourceOwner,
    ) -> Result<(), CommandAuthorizationError> {
        // Each deferred authorization boundary performs at most one projected
        // actor read and one distinct personal-owner read, never per stream frame.
        if let Some(subject) = actor.ordinary_subject() {
            self.require_command_account(subject).await?;
        }
        if let ResourceOwner::Person { subject } = owner {
            if actor.ordinary_subject() != Some(subject) {
                self.require_command_account(subject).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn require_admission_actor_owner_accounts(
        &self,
        actor: &ResourceActor,
        owner: &ResourceOwner,
    ) -> Result<(), CommandAuthorizationError> {
        if let Some(subject) = actor.ordinary_subject() {
            if !super::identity_lifetime::request_opening_standing_covers(self, subject) {
                self.require_command_account(subject).await?;
            }
        }
        if let ResourceOwner::Person { subject } = owner {
            if actor.ordinary_subject() != Some(subject)
                && !super::identity_lifetime::request_opening_standing_covers(self, subject)
            {
                self.require_command_account(subject).await?;
            }
        }
        Ok(())
    }
}

pub(super) fn deletion_problem() -> Response {
    problem(AccountDeletionError::InProgress)
}
fn problem(error: AccountDeletionError) -> Response {
    let mut response = layer1_public::rest::account_deletion_problem(error);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-store".parse().expect("static cache policy"),
    );
    response
}
pub(super) fn unavailable() -> Response {
    let mut response = super::middleware::store_failure();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-store".parse().expect("static cache policy"),
    );
    response
}

#[cfg(test)]
#[path = "account_standing_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "account_standing_fallback_tests.rs"]
mod fallback_tests;
