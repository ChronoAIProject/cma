//! Production stack witnesses on Tokio workers with a requested stack of
//! 2 MiB, shared by the Part B/E/K/L witness modules. Fixtures are built on
//! a separate large-stack setup runtime, so only the production entry runs on
//! the measured workers. Worker starts and witness entries are printed as
//! they happen, so an aborted run still names its workers. The OS-reported
//! stack bound follows the reviewed Part D witness: Darwin may report up to
//! 64 KiB above the request, Linux reports the request exactly.
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tracing_subscriber::{layer::SubscriberExt as _, registry::LookupSpan, Layer};

pub(crate) const TWO_MIB: usize = 2_097_152;
const SETUP_STACK: usize = 64 * 1024 * 1024;
pub(crate) const WORKER_NAME: &str = "parte-stack-worker";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) thread: String,
    pub(crate) id: String,
    pub(crate) stack: usize,
}

/// The calling thread's name, id and OS-reported stack size.
pub(crate) fn site() -> Site {
    let current = std::thread::current();
    Site {
        thread: current.name().unwrap_or("<unnamed>").to_owned(),
        id: format!("{:?}", current.id()),
        stack: os_stack_size(),
    }
}

fn page_size() -> usize {
    // SAFETY: sysconf only reads a process-wide constant.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap()
}

#[cfg(target_os = "macos")]
fn os_stack_size() -> usize {
    // SAFETY: reads the calling thread's own stack attribute.
    unsafe { libc::pthread_get_stacksize_np(libc::pthread_self()) }
}

/// Darwin reports a small platform allowance above the requested size; the
/// raw value is printed with the page size. Linux reports the request.
#[cfg(target_os = "macos")]
fn check_stack(requested: usize, reported: usize) -> bool {
    (requested..=requested + 65_536).contains(&reported)
}

#[cfg(target_os = "linux")]
fn os_stack_size() -> usize {
    let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
    let mut base = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: the attribute is initialized by pthread_getattr_np for the
    // calling thread and destroyed after its stack is read.
    unsafe {
        assert_eq!(
            libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()),
            0
        );
        assert_eq!(
            libc::pthread_attr_getstack(attr.as_ptr(), &mut base, &mut size),
            0
        );
        libc::pthread_attr_destroy(attr.as_mut_ptr());
    }
    size
}

#[cfg(target_os = "linux")]
fn check_stack(requested: usize, reported: usize) -> bool {
    requested == reported
}

/// One captured tracing event with the witness label of its span, if any,
/// and the thread that emitted it.
#[derive(Clone, Debug)]
pub(crate) struct Marker {
    pub(crate) fields: BTreeMap<String, String>,
    pub(crate) label: Option<String>,
    pub(crate) site: Site,
}

#[derive(Clone, Default)]
pub(crate) struct Capture(Arc<Mutex<Vec<Marker>>>);

struct Label(String);

struct Fields(BTreeMap<String, String>);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl<S> Layer<S> for Capture
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields(BTreeMap::new());
        attrs.record(&mut fields);
        if let (Some(label), Some(span)) = (fields.0.remove("witness"), ctx.span(id)) {
            span.extensions_mut().insert(Label(label));
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: tracing_subscriber::layer::Context<'_, S>) {
        let mut fields = Fields(BTreeMap::new());
        event.record(&mut fields);
        let label = ctx.event_scope(event).and_then(|scope| {
            scope
                .from_root()
                .find_map(|span| span.extensions().get::<Label>().map(|l| l.0.clone()))
        });
        self.0.lock().unwrap().push(Marker {
            fields: fields.0,
            label,
            site: site(),
        });
    }
}

impl Capture {
    /// Install the process-wide capture. Each witness runs in its own
    /// process, as the Mongo contract runner executes every test.
    pub(crate) fn install() -> Self {
        let capture = Self::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(capture.clone()),
        )
        .expect("run each stack witness in its own process");
        capture
    }

    /// Events whose message and fields match exactly.
    pub(crate) fn matching(&self, message: &str, pairs: &[(&str, &str)]) -> Vec<Marker> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|marker| {
                marker.fields.get("message").map(String::as_str) == Some(message)
                    && pairs
                        .iter()
                        .all(|(k, v)| marker.fields.get(*k).map(String::as_str) == Some(*v))
            })
            .cloned()
            .collect()
    }

    /// The sites of at least one matching event, labelled for `verify`.
    pub(crate) fn sites(
        &self,
        what: &str,
        message: &str,
        pairs: &[(&str, &str)],
    ) -> Vec<(String, Site)> {
        let found = self.matching(message, pairs);
        assert!(!found.is_empty(), "no `{message}` marker for {what}");
        found
            .into_iter()
            .map(|marker| {
                eprintln!("parte-witness marker {what}: {marker:?}");
                (format!("{what}: {message}"), marker.site)
            })
            .collect()
    }
}

/// A multi-thread runtime whose workers request `stack` bytes.
pub(crate) struct Workers {
    pub(crate) runtime: tokio::runtime::Runtime,
    started: Arc<Mutex<Vec<Site>>>,
    stack: usize,
}

impl Workers {
    pub(crate) fn new(stack: usize) -> Self {
        let started = Arc::new(Mutex::new(Vec::new()));
        let record = started.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(WORKER_NAME)
            .thread_stack_size(stack)
            .on_thread_start(move || {
                let site = site();
                eprintln!(
                    "parte-witness worker-start {site:?} requested={stack} page={}",
                    page_size()
                );
                record.lock().unwrap().push(site);
            })
            .enable_all()
            .build()
            .unwrap();
        Self {
            runtime,
            started,
            stack,
        }
    }

    /// Every thread the runtime started, and every witness site, ran on a
    /// worker with the requested OS stack size.
    pub(crate) fn verify(&self, sites: impl IntoIterator<Item = (String, Site)>) {
        let started = self.started.lock().unwrap().clone();
        assert!(started.len() >= 2, "workers started: {started:?}");
        let ids: Vec<_> = started.iter().map(|site| site.id.clone()).collect();
        let sites: Vec<_> = sites.into_iter().collect();
        assert!(!sites.is_empty());
        for (what, site) in started
            .into_iter()
            .map(|site| ("started".to_owned(), site))
            .chain(sites)
        {
            eprintln!(
                "parte-witness site {what}: {site:?} requested={} page={}",
                self.stack,
                page_size()
            );
            assert_eq!(site.thread, WORKER_NAME, "{what}: {site:?}");
            assert!(ids.contains(&site.id), "{what}: {site:?} not in {ids:?}");
            assert!(check_stack(self.stack, site.stack), "{what}: {site:?}");
        }
    }
}

/// A large-stack runtime for fixture setup and readback only.
pub(crate) fn setup_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("parte-fixture-setup")
        .thread_stack_size(SETUP_STACK)
        .enable_all()
        .build()
        .unwrap()
}

/// Polls `future` as a task of `runtime`; the calling thread only joins it.
pub(crate) fn on<T: Send + 'static>(
    runtime: &tokio::runtime::Runtime,
    future: impl Future<Output = T> + Send + 'static,
) -> T {
    match runtime.block_on(runtime.spawn(future)) {
        Ok(value) => value,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => panic!("{error}"),
    }
}

/// Runs `future` as a task of the measured workers, recording the site that
/// first polled it as the witness entry. The future arrives already pinned
/// on the heap, so the entry adds only a pointer to the measured stack.
pub(crate) fn on_workers<T: Send + 'static>(
    workers: &Workers,
    what: &'static str,
    future: futures_util::future::BoxFuture<'static, T>,
) -> (T, (String, Site)) {
    on(&workers.runtime, async move {
        let entry = site();
        eprintln!("parte-witness entry {what}: {entry:?}");
        (future.await, (format!("entry {what}"), entry))
    })
}

/// The measured workers set their stack size explicitly. Record the
/// inherited setting, which the qualification runner leaves unset.
pub(crate) fn record_environment(witness: &str) {
    eprintln!(
        "parte-witness {witness} RUST_MIN_STACK={:?} page={}",
        std::env::var_os("RUST_MIN_STACK"),
        page_size()
    );
}
