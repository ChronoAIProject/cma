//! Epoch-rotated isolated MongoDB driver client pool for fenced transactions.
//!
//! Deadline-bounded transactions check out an [`IsolatedClientEpoch`] from a
//! dedicated `mongodb::Client` with its own `ServerSessionPool`. On an
//! ambiguous or timed-out `killSessions`, the entire epoch's `Client` is
//! atomically detached and replaced with a fresh `Client` before dropping the
//! affected `ClientSession`, so retired `lsid`s can never re-enter an active
//! session pool regardless of topology session timeout or drop-time aborts.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use mongodb::options::ClientOptions;
use mongodb::{Client, ClientSession};

use super::isolated_pool_rules::{
    checkout_plan, epoch_build_source, epoch_record, handoff_retired_client,
    initial_factory_result, initial_pool_state, isolated_source, prebuild_epoch,
    retired_queue_plan, retired_reaper_runtime, retirement_access, rotation_plan, ClientSource,
    EpochRecord, PoolState, ReaperRuntime, RetirementAccess,
};

/// Bounds `Client::shutdown().immediate(true)` per retired client so an
/// unreachable cluster cannot stall the single background reaper.
const RETIRED_CLIENT_SHUTDOWN_DEADLINE: Duration = Duration::from_secs(5);

type ClientFactory = Arc<dyn Fn() -> mongodb::error::Result<Client> + Send + Sync>;

struct RetiredClient {
    client: Client,
    sessions: Vec<ClientSession>,
}

#[derive(Default)]
struct ReaperState {
    queue: VecDeque<RetiredClient>,
    worker_running: bool,
}

#[derive(Default)]
struct RetiredClientReaper {
    state: Mutex<ReaperState>,
    retired_clients: OnceLock<AtomicUsize>,
}

impl RetiredClientReaper {
    // formal: open — Hold retired clients under the queue lock and distinguish a refused runtime lookup before choosing the shutdown path. | MongoDB clients, mutex and Tokio | retired_queue_plan preserves capacity and worker authority; retired_reaper_runtime preserves the exact error and the existing drain disposition. | retired_reaper_runtime_rule
    fn enqueue(self: &Arc<Self>, retired: RetiredClient) {
        let (evicted, spawn_worker) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let plan = retired_queue_plan(state.queue.len(), state.worker_running);
            let evicted = if plan.evict_oldest {
                state.queue.pop_front()
            } else {
                None
            };
            state.queue.push_back(retired);
            if let Some(count) = self.retired_clients.get() {
                count.fetch_add(1, Ordering::SeqCst);
            }
            if plan.start_worker {
                state.worker_running = true;
            }
            (evicted, plan.start_worker)
        };
        drop(evicted);
        let runtime =
            match retired_reaper_runtime(spawn_worker.then(tokio::runtime::Handle::try_current)) {
                ReaperRuntime::Idle => return,
                ReaperRuntime::Spawn(runtime) => runtime,
                ReaperRuntime::DrainWithoutWorker(error) => {
                    tracing::warn!(%error, "retired client shutdown worker could not start");
                    let drained = {
                        let mut state = self
                            .state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        state.worker_running = false;
                        std::mem::take(&mut state.queue)
                    };
                    drop(drained);
                    return;
                }
            };
        let reaper = Arc::clone(self);
        runtime.spawn(async move {
            loop {
                let next = {
                    let mut state = reaper
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match state.queue.pop_front() {
                        Some(entry) => entry,
                        None => {
                            state.worker_running = false;
                            return;
                        }
                    }
                };
                let RetiredClient { client, sessions } = next;
                let _ = tokio::time::timeout(
                    RETIRED_CLIENT_SHUTDOWN_DEADLINE,
                    client.shutdown().immediate(true),
                )
                .await;
                // Drop retired sessions only after `client.shutdown().immediate(true)`
                // has marked the client shut down so neither `endSessions` nor
                // drop-time `abortTransaction` can touch a retired lsid on the wire.
                drop(sessions);
            }
        });
    }
}

#[cfg(test)]
mod reaper_tests {
    use super::*;

    #[tokio::test]
    async fn retired_queue_evicts_only_the_oldest_client_at_capacity() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let client = Client::with_options(options).unwrap();
        let reaper = Arc::new(RetiredClientReaper::default());
        reaper.state.lock().unwrap().worker_running = true;
        reaper.retired_clients.get_or_init(AtomicUsize::default);

        let mut ids = Vec::new();
        for _ in 0..129 {
            let session = client.start_session().await.unwrap();
            ids.push(session.id().clone());
            reaper.enqueue(RetiredClient {
                client: client.clone(),
                sessions: vec![session],
            });
        }

        let state = reaper.state.lock().unwrap();
        let retained: Vec<_> = state
            .queue
            .iter()
            .map(|entry| entry.sessions[0].id())
            .collect();
        let expected: Vec<_> = ids[1..].iter().collect();
        assert_eq!(retained, expected);
        assert_eq!(state.queue.len(), 128);
        assert!(state.worker_running);
        assert_eq!(
            reaper.retired_clients.get().unwrap().load(Ordering::SeqCst),
            129
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn retired_queue_claims_the_idle_worker_before_returning() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let client = Client::with_options(options).unwrap();
        let reaper = Arc::new(RetiredClientReaper::default());

        reaper.enqueue(RetiredClient {
            client: client.clone(),
            sessions: Vec::new(),
        });
        {
            let state = reaper.state.lock().unwrap();
            assert!(state.worker_running);
            assert_eq!(state.queue.len(), 1);
        }
        reaper.enqueue(RetiredClient {
            client,
            sessions: Vec::new(),
        });
        assert_eq!(reaper.state.lock().unwrap().queue.len(), 2);
    }

    #[tokio::test]
    async fn only_a_retired_owned_epoch_hands_its_original_sessions_to_the_reaper() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let client = Client::with_options(options).unwrap();
        let reaper = Arc::new(RetiredClientReaper::default());
        reaper.state.lock().unwrap().worker_running = true;

        let fallback = IsolatedClientEpoch::fallback(1, client.clone());
        fallback.stash_retired_session(client.start_session().await.unwrap());
        assert!(fallback.retired_sessions.lock().unwrap().is_empty());
        drop(fallback);

        let live = IsolatedClientEpoch::isolated(2, client.clone(), Arc::clone(&reaper));
        live.stash_retired_session(client.start_session().await.unwrap());
        assert_eq!(live.retired_sessions.lock().unwrap().len(), 1);
        drop(live);
        assert!(reaper.state.lock().unwrap().queue.is_empty());

        let retired = Arc::new(IsolatedClientEpoch::isolated(
            3,
            client.clone(),
            Arc::clone(&reaper),
        ));
        let session = client.start_session().await.unwrap();
        let expected = session.id().clone();
        retired.stash_retired_session(session);
        retired.mark_retired();
        let last_owner = Arc::clone(&retired);
        drop(retired);
        assert!(reaper.state.lock().unwrap().queue.is_empty());
        drop(last_owner);
        let state = reaper.state.lock().unwrap();
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue[0].sessions.len(), 1);
        assert_eq!(state.queue[0].sessions[0].id(), &expected);
    }

    #[tokio::test]
    async fn unavailable_reaper_runtime_drains_the_claimed_queue() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let client = Client::with_options(options).unwrap();
        let reaper = Arc::new(RetiredClientReaper::default());
        reaper.retired_clients.get_or_init(AtomicUsize::default);
        let on_thread = Arc::clone(&reaper);
        std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current()
                .unwrap_err()
                .is_missing_context());
            on_thread.enqueue(RetiredClient {
                client,
                sessions: Vec::new(),
            });
        })
        .join()
        .unwrap();
        let state = reaper.state.lock().unwrap();
        assert!(!state.worker_running);
        assert!(state.queue.is_empty());
        assert_eq!(
            reaper.retired_clients.get().unwrap().load(Ordering::SeqCst),
            1
        );
    }

    #[tokio::test]
    async fn initial_factory_error_is_reported_once_before_retrying_epoch_one() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let factory_calls = Arc::clone(&calls);
        let pool = IsolatedClientPool::from_factory(Arc::new(move || {
            if factory_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(mongodb::error::Error::custom("initial factory failure"))
            } else {
                Client::with_options(options.clone())
            }
        }));

        assert!(pool.uses_isolated_clients());
        assert_eq!(pool.current_epoch(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let error = pool
            .checkout()
            .err()
            .expect("first checkout returns the retained error");
        assert_eq!(error.get_custom::<&str>(), Some(&"initial factory failure"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(pool.current_epoch(), None);
        let epoch = pool.checkout().unwrap();
        assert_eq!(epoch.epoch(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(Arc::ptr_eq(&epoch, &pool.checkout().unwrap()));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn checkout_retries_the_same_epoch_after_a_factory_failure() {
        let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let factory_calls = Arc::clone(&calls);
        let factory: ClientFactory = Arc::new(move || {
            if factory_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(mongodb::error::Error::custom("first factory call fails"))
            } else {
                Client::with_options(options.clone())
            }
        });
        let pool = IsolatedClientPool {
            source: ClientSource::Isolated(factory),
            state: Mutex::new(IsolatedPoolState {
                epochs: PoolState {
                    current: None,
                    next_epoch: 41,
                },
                initial_failure: None,
            }),
            reaper: Arc::new(RetiredClientReaper::default()),
            rotations: AtomicUsize::new(0),
        };

        let failed = pool.checkout().err().expect("the first factory call fails");
        assert_eq!(
            failed.get_custom::<&str>(),
            Some(&"first factory call fails")
        );
        assert_eq!(pool.current_epoch(), None);
        let first = pool.checkout().unwrap();
        assert_eq!(first.epoch(), 41);
        let reused = pool.checkout().unwrap();
        assert!(Arc::ptr_eq(&first, &reused));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(pool.retire_epoch(&first));
        assert_eq!(pool.current_epoch(), Some(42));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}

/// One isolated driver client epoch and its own `ServerSessionPool`.
///
/// While any transaction or in-flight cleanup holds an `Arc<IsolatedClientEpoch>`,
/// its `Client` stays alive so healthy concurrent siblings finish uninterrupted.
/// Once retired and the last reference drops, `Drop` hands the `Client` and any
/// stashed ambiguously-killed `ClientSession`s to [`RetiredClientReaper`].
pub struct IsolatedClientEpoch {
    epoch: u64,
    client: Option<Client>,
    owns_client: bool,
    reaper: Option<Arc<RetiredClientReaper>>,
    retired: AtomicBool,
    retired_sessions: Mutex<Vec<ClientSession>>,
}

impl IsolatedClientEpoch {
    // formal: core — Start the original isolated client and its reaper under the requested epoch. | MongoDB client | Apply the owned record with an empty session queue. | transaction_terminal::isolated_pool_rules::epoch_record
    fn isolated(epoch: u64, client: Client, reaper: Arc<RetiredClientReaper>) -> Self {
        Self::from_record(epoch_record(
            epoch,
            ClientSource::Isolated((client, reaper)),
        ))
    }

    // formal: core — Start the original borrowed client without ownership or a reaper. | MongoDB client | Apply the fallback record with an empty session queue. | transaction_terminal::isolated_pool_rules::epoch_record
    fn fallback(epoch: u64, client: Client) -> Self {
        Self::from_record(epoch_record(epoch, ClientSource::Fallback(client)))
    }

    // formal: no decision — Install the recorded values and create the empty retired session queue.
    fn from_record(record: EpochRecord<Client, Arc<RetiredClientReaper>>) -> Self {
        Self {
            epoch: record.epoch,
            client: Some(record.client),
            owns_client: record.owns_client,
            reaper: record.reaper,
            retired: AtomicBool::new(record.retired),
            retired_sessions: Mutex::new(Vec::new()),
        }
    }

    // formal: no decision — Return the epoch's own number.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    // formal: blocked — Lend the client that the epoch keeps until it is dropped. | MongoDB client | Only the drop of the epoch takes the client out. | isolated_sessions::a_borrowed_epoch_lends_its_client_and_is_never_retired
    pub fn client(&self) -> &Client {
        self.client
            .as_ref()
            .expect("isolated client remains live until epoch drop")
    }

    // formal: no decision — Return the recorded ownership.
    pub fn owns_client(&self) -> bool {
        self.owns_client
    }

    // formal: blocked — Record that the epoch is retired. | standard atomics | Decided by transaction_terminal::isolated_pool_rules::retirement_access before the call. | isolated_sessions::a_retired_owned_client_is_counted_once_after_tracking_starts
    fn mark_retired(&self) {
        self.retired.store(true, Ordering::SeqCst);
    }

    /// Retain an ambiguously-killed session on its retiring epoch until this
    /// epoch's `Client` has completed `shutdown().immediate(true)`.
    // formal: core — Retain the exact session only on an owned epoch. | MongoDB session and mutex | Drop a borrowed client's session or push the original owned session unchanged. | transaction_terminal::isolated_pool_rules::retirement_access
    pub fn stash_retired_session(&self, session: ClientSession) {
        if matches!(
            retirement_access(self.owns_client),
            RetirementAccess::LeaveFallback
        ) {
            drop(session);
            return;
        }
        let mut sessions = self
            .retired_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sessions.push(session);
    }
}

impl Drop for IsolatedClientEpoch {
    // formal: core — Send the original retired owned client and sessions to its reaper. | MongoDB client and mutex | Drain sessions, take the client and apply the handoff decision. Drop sessions before dropping a locally released client. | transaction_terminal::isolated_pool_rules::handoff_retired_client
    fn drop(&mut self) {
        let retired_sessions = std::mem::take(
            &mut *self
                .retired_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let Some(client) = self.client.take() else {
            drop(retired_sessions);
            return;
        };
        let owned_retired = self
            .owns_client
            .then(|| self.retired.load(Ordering::SeqCst));
        let handoff = handoff_retired_client(owned_retired, self.reaper.is_some());
        if let Some(reaper) = self.reaper.take_if(|_| handoff) {
            reaper.enqueue(RetiredClient {
                client,
                sessions: retired_sessions,
            });
            return;
        }
        drop(retired_sessions);
        drop(client);
    }
}

struct IsolatedPoolState {
    epochs: PoolState<Arc<IsolatedClientEpoch>>,
    initial_failure: Option<mongodb::error::Error>,
}

pub struct IsolatedClientPool {
    source: ClientSource<ClientFactory, Client>,
    state: Mutex<IsolatedPoolState>,
    reaper: Arc<RetiredClientReaper>,
    rotations: AtomicUsize,
}

impl IsolatedClientPool {
    // formal: no decision — Supply the original MongoDB client options to the pool factory.
    pub fn from_options(options: ClientOptions) -> Self {
        let connect = Arc::new(move || Client::with_options(options.clone()));
        Self::from_factory(connect)
    }

    // formal: open — Preserve the original prebuilt epoch or error while keeping the pool available to its owner. | MongoDB client and Tokio runtime | initial_factory_result and initial_pool_state preserve the original observation and exact starting epoch. | initial_factory_result_rule
    fn from_factory(factory: ClientFactory) -> Self {
        let reaper = Arc::new(RetiredClientReaper::default());
        let epoch = prebuild_epoch(tokio::runtime::Handle::try_current().is_ok());
        let observed = epoch.map(|epoch| {
            factory().map(|client| {
                Arc::new(IsolatedClientEpoch::isolated(
                    epoch,
                    client,
                    Arc::clone(&reaper),
                ))
            })
        });
        let (current, initial_failure) = initial_factory_result(observed);
        Self {
            source: ClientSource::Isolated(factory),
            state: Mutex::new(IsolatedPoolState {
                epochs: initial_pool_state(current),
                initial_failure,
            }),
            reaper,
            rotations: AtomicUsize::new(0),
        }
    }

    // formal: core — Retain the supplied fallback client and leave its first epoch for checkout. | MongoDB client | Store the original borrowed client and seed its empty state through the same rule. | transaction_terminal::isolated_pool_rules::initial_pool_state
    pub fn fallback(client: Client) -> Self {
        Self {
            source: ClientSource::Fallback(client),
            state: Mutex::new(IsolatedPoolState {
                epochs: initial_pool_state(None),
                initial_failure: None,
            }),
            reaper: Arc::new(RetiredClientReaper::default()),
            rotations: AtomicUsize::new(0),
        }
    }

    // formal: blocked — Deliver the original initial factory error once, then reuse or build the exact epoch. | MongoDB client and mutex | Option::take consumes the single stored failure under the same lock as checkout_plan and epoch publication. | isolated_pool_initial_state_follows_runtime_and_factory
    pub fn checkout(&self) -> mongodb::error::Result<Arc<IsolatedClientEpoch>> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(error) = state.initial_failure.take() {
            return Err(error);
        }
        match checkout_plan(state.epochs.current.as_ref(), state.epochs.next_epoch) {
            Ok(current) => Ok(Arc::clone(current)),
            Err(plan) => {
                let epoch = self.build_epoch(plan.replacement)?;
                state.epochs.next_epoch = plan.next;
                state.epochs.current = Some(Arc::clone(&epoch));
                Ok(epoch)
            }
        }
    }

    /// Atomically detach `failed` from `current` and replace it with a fresh
    /// isolated `Client` if `failed` is still the active epoch.
    // formal: no decision — Forward the failed epoch with eager replacement.
    pub fn retire_epoch(&self, failed: &IsolatedClientEpoch) -> bool {
        self.retire_epoch_with(failed, true)
    }

    // formal: no decision — Forward the failed epoch with replacement deferred to checkout.
    pub(super) fn retire_epoch_without_prebuild(&self, failed: &IsolatedClientEpoch) -> bool {
        self.retire_epoch_with(failed, false)
    }

    // formal: open — Retire the exact failed owned epoch and prebuild its replacement only when requested. | MongoDB client and mutex | Apply rotation_plan under the lock. The runtime-failure route reserves the original replacement for checkout. | isolated_epoch_rotation_rule
    fn retire_epoch_with(&self, failed: &IsolatedClientEpoch, prebuild: bool) -> bool {
        if matches!(
            retirement_access(failed.owns_client()),
            RetirementAccess::LeaveFallback
        ) {
            return false;
        }
        failed.mark_retired();
        let (rotated, detached) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(rotation) = rotation_plan(
                state.epochs.current.as_ref().map(|epoch| epoch.epoch),
                failed.epoch,
                state.epochs.next_epoch,
            ) else {
                return false;
            };
            let old = state.epochs.current.take();
            state.epochs.next_epoch = rotation.replacement;
            if prebuild {
                state.epochs.next_epoch = rotation.next;
                match self.build_epoch(rotation.replacement) {
                    Ok(fresh) => state.epochs.current = Some(fresh),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            retired_epoch = failed.epoch,
                            "failed to prebuild replacement isolated MongoDB client; will retry on next checkout"
                        );
                    }
                }
            }
            self.rotations.fetch_add(1, Ordering::SeqCst);
            (true, old)
        };
        drop(detached);
        rotated
    }

    // formal: core — Build or borrow the client for the exact requested epoch. | MongoDB client | Apply the selected source and epoch, preserving the original factory error and borrowed client. | transaction_terminal::isolated_pool_rules::epoch_build_source
    fn build_epoch(&self, epoch: u64) -> mongodb::error::Result<Arc<IsolatedClientEpoch>> {
        match epoch_build_source(&self.source, epoch) {
            ClientSource::Isolated((factory, epoch)) => {
                let client = factory()?;
                Ok(Arc::new(IsolatedClientEpoch::isolated(
                    epoch,
                    client,
                    Arc::clone(&self.reaper),
                )))
            }
            ClientSource::Fallback((client, epoch)) => Ok(Arc::new(IsolatedClientEpoch::fallback(
                epoch,
                client.clone(),
            ))),
        }
    }

    // formal: core — Tell whether the pool builds its own clients. | transaction_terminal::isolated_pool_rules::isolated_source
    pub fn uses_isolated_clients(&self) -> bool {
        isolated_source(&self.source)
    }

    // formal: blocked — Read the number of the live epoch under the lock. | standard mutex | The guarded state is library state. A pool without a live epoch has no number. | isolated_epoch_rotation_requires_live_owned_epoch
    pub fn current_epoch(&self) -> Option<u64> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .epochs
            .current
            .as_ref()
            .map(|epoch| epoch.epoch)
    }

    // formal: blocked — Read how often the pool replaced its epoch. | standard atomics | The counter is library state. | isolated_epoch_rotation_requires_live_owned_epoch
    pub fn rotations(&self) -> usize {
        self.rotations.load(Ordering::SeqCst)
    }

    // formal: blocked — Start the count of retired clients once. | standard once cell | The cell keeps its first counter. | isolated_sessions::a_retired_owned_client_is_counted_once_after_tracking_starts
    pub fn track_retired_clients(&self) {
        self.reaper
            .retired_clients
            .get_or_init(AtomicUsize::default);
    }

    // formal: blocked — Read the count of retired clients. | standard once cell and atomics | Without tracking there is no counter. | isolated_sessions::a_retired_owned_client_is_counted_once_after_tracking_starts
    pub fn retired_clients(&self) -> Option<usize> {
        self.reaper
            .retired_clients
            .get()
            .map(|count| count.load(Ordering::SeqCst))
    }
}
