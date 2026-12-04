//! The 2 MiB production-worker witness for fixture-driven numbered operations.
//!
//! While a witness is armed on the fixture's thread, every fixture step spawns
//! the Sandbox sweep task the production scheduler spawns
//! (`scheduler::routed_sandbox_sweep_task`) on a multi-thread Tokio runtime
//! whose native workers have 2,097,152-byte stacks, instead of polling the
//! worker inline. The sweep is built and polled inside that task, as in
//! production; each poll records its thread and that thread's OS stack size.
use super::*;
use layer2_core::sandbox::store::SandboxStoreError;
use std::cell::RefCell;
use std::future::Future;
use std::sync::Mutex;
use std::thread::ThreadId;

const WORKER_STACK_BYTES: usize = 2 * 1024 * 1024;
const WORKER_NAME: &str = "cma-prod-worker-2mib";

thread_local! {
    static ARMED: RefCell<Option<Arc<ProductionWorkers>>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug)]
struct Poll {
    thread: ThreadId,
    name: Option<String>,
    stack_bytes: Option<usize>,
}

pub(super) struct ProductionWorkers {
    runtime: Option<tokio::runtime::Runtime>,
    workers: Arc<Mutex<Vec<ThreadId>>>,
    polls: Arc<Mutex<Vec<Poll>>>,
    sweeps: Mutex<Vec<usize>>,
}

impl ProductionWorkers {
    fn start() -> Self {
        let workers = Arc::new(Mutex::new(Vec::new()));
        let started = workers.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(WORKER_NAME)
            .thread_stack_size(WORKER_STACK_BYTES)
            .on_thread_start(move || started.lock().unwrap().push(std::thread::current().id()))
            .enable_all()
            .build()
            .unwrap();
        Self {
            runtime: Some(runtime),
            workers,
            polls: Arc::default(),
            sweeps: Mutex::default(),
        }
    }

    pub(super) fn armed() -> Option<Arc<Self>> {
        ARMED.with(|armed| armed.borrow().clone())
    }

    /// One sweep task, spawned on a 2 MiB worker exactly as the scheduler
    /// spawns it, polled to completion there.
    async fn sweep(&self, worker: Arc<SandboxWorker>) -> Result<usize, SandboxStoreError> {
        let polls = self.polls.clone();
        let task = crate::sandbox::scheduler::routed_sandbox_sweep_task(
            worker,
            DispatchRouting::fixture(),
        );
        let spawned = self.runtime.as_ref().unwrap().spawn(async move {
            let mut task = std::pin::pin!(task);
            std::future::poll_fn(|cx| {
                record(&polls);
                task.as_mut().poll(cx)
            })
            .await
        });
        let result = spawned.await.expect("the production sweep task completes");
        if let Ok(completed) = &result {
            self.sweeps.lock().unwrap().push(*completed);
        }
        result
    }

    fn assert_witnessed(&self, label: &str) {
        let workers = self.workers.lock().unwrap().clone();
        let polls = self.polls.lock().unwrap().clone();
        let sweeps = self.sweeps.lock().unwrap().clone();
        let fixture = std::thread::current().id();
        assert!(
            sweeps.iter().any(|completed| *completed > 0),
            "{label}: no production sweep completed an operation step: {sweeps:?}"
        );
        assert!(!polls.is_empty(), "{label}: no production sweep was polled");
        for poll in &polls {
            assert_ne!(
                poll.thread, fixture,
                "{label}: polled on the fixture thread"
            );
            assert!(
                workers.contains(&poll.thread),
                "{label}: off the workers: {poll:?}"
            );
            assert_eq!(poll.name.as_deref(), Some(WORKER_NAME), "{label}: {poll:?}");
            let bytes = poll
                .stack_bytes
                .expect("the worker's OS stack size is readable");
            assert!(
                bytes.abs_diff(WORKER_STACK_BYTES) <= 64 * 1024,
                "{label}: a {bytes}-byte worker stack is not 2 MiB: {poll:?}"
            );
        }
        let mut threads: Vec<_> = polls
            .iter()
            .map(|poll| format!("{:?}", poll.thread))
            .collect();
        threads.sort();
        threads.dedup();
        let mut stacks: Vec<_> = polls.iter().filter_map(|poll| poll.stack_bytes).collect();
        stacks.sort_unstable();
        stacks.dedup();
        eprintln!(
            "2 MiB production witness [{label}]: sweeps={} completed={sweeps:?} polls={} \
             worker_threads={threads:?} name={WORKER_NAME} os_stack_bytes={stacks:?}",
            sweeps.len(),
            polls.len()
        );
    }
}

impl Drop for ProductionWorkers {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

fn record(polls: &Mutex<Vec<Poll>>) {
    let thread = std::thread::current();
    polls.lock().unwrap().push(Poll {
        thread: thread.id(),
        name: thread.name().map(str::to_owned),
        stack_bytes: os_stack_bytes(),
    });
}

#[cfg(target_os = "macos")]
fn os_stack_bytes() -> Option<usize> {
    // SAFETY: reads the calling thread's own stack size; no memory is passed.
    Some(unsafe { libc::pthread_get_stacksize_np(libc::pthread_self()) })
}

#[cfg(target_os = "linux")]
fn os_stack_bytes() -> Option<usize> {
    let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
    // SAFETY: getattr initialises `attr` for the calling thread before it is
    // read, and the initialised attribute is destroyed exactly once.
    unsafe {
        if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
            return None;
        }
        let mut bytes = 0;
        let read = libc::pthread_attr_getstacksize(attr.as_ptr(), &mut bytes) == 0;
        libc::pthread_attr_destroy(attr.as_mut_ptr());
        read.then_some(bytes)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn os_stack_bytes() -> Option<usize> {
    None
}

impl FencedNativeFixture {
    /// Run a fixture test on the named fixture thread with every fixture step
    /// dispatched as the production sweep task on 2 MiB workers, then require
    /// and print the witness.
    pub(in crate::sandbox::worker_tests) fn on_production_workers<F>(
        label: &'static str,
        test: impl FnOnce() -> F + Send + 'static,
    ) where
        F: std::future::Future<Output = ()>,
    {
        crate::dependency_test_support::on_test_stack(move || async move {
            let workers = Arc::new(ProductionWorkers::start());
            ARMED.with(|armed| *armed.borrow_mut() = Some(workers.clone()));
            test().await;
            ARMED.with(|armed| armed.borrow_mut().take());
            workers.assert_witnessed(label);
        });
    }

    /// One fixture step through the production sweep on a 2 MiB worker.
    pub(super) async fn step_on_production_workers(
        &self,
        id: &SandboxId,
        now: SystemTime,
        worker: Arc<SandboxWorker>,
        workers: &ProductionWorkers,
    ) {
        let due = self.retry_at(id).await.map_or(now, |retry| retry.max(now));
        if let Ok(wait) = due.duration_since(SystemTime::now()) {
            tokio::time::sleep(wait).await;
        }
        let progressed = workers.sweep(worker).await.unwrap() > 0;
        let stored = self.stored(id).await;
        assert!(
            progressed
                || self
                    .retry_at(id)
                    .await
                    .is_some_and(|retry| retry > SystemTime::now()),
            "numbered operation did not run on the production workers: {stored:?}"
        );
    }
}
