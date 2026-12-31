//! Endpoint-keyed cache of parsed signing keys with one independent refresh per endpoint.
use self::http_policy::{key_http_policy, KeyHttpPolicy, KeyTotalTimeout};
use self::lookup::{
    clear_lost_refresh, completed_key, endpoint_full, endpoint_referenced, key_cache_defaults,
    key_window_open, plan_completed_flight, plan_lookup, plan_refresh_publication, prepare_refresh,
    CompletedFlight, FlightRole, Lookup, RecheckedCache, RefreshStart, RefreshStep,
};
use self::transport::{
    allows_announced_length, allows_key_body_chunk, connection_source, key_body_failure,
    key_fetch_request, key_request_failure, key_response, IoSource, KeyResponse,
};
use crate::retry_after::RetryAfter;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub(crate) mod http_policy;
pub(crate) mod lookup;
pub(crate) mod transport;

pub trait KeySet: Send + Sync + 'static {
    fn contains(&self, kid: &str) -> bool;
}
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub ttl: Duration,
    /// Keep this longer than the fetch deadline to coalesce a burst into one fetch.
    pub cooldown: Duration,
    pub max_endpoints: usize,
    pub max_body_bytes: usize,
}
impl Config {
    // formal: core — Preserve the original TTL and capacity with the exact cache defaults. | std::time::Duration | Duration converts only the proved cooldown seconds. | signing_keys::lookup::key_cache_defaults
    pub fn new(ttl: Duration, max_endpoints: usize) -> Self {
        let defaults = key_cache_defaults(ttl, max_endpoints);
        Self {
            ttl: defaults.ttl,
            cooldown: Duration::from_secs(defaults.cooldown_seconds),
            max_endpoints: defaults.max_endpoints,
            max_body_bytes: defaults.max_body_bytes,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportFailure {
    Transient {
        cause: TransportCause,
        retry_after: Option<RetryAfter>,
    },
    Request,
    Status,
    Bounds,
    Body,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransportCause {
    Timeout,
    Connection,
    Http502,
    Http503,
    Http429,
    BodyTimeout,
    BodyRead,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<E> {
    UnknownKey,
    Throttled,
    Refresh { error: E, retry_after: RetryAfter },
    Cooldown { error: E, retry_after: RetryAfter },
    FlightLost,
    Capacity,
}
pub type FetchFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<u8>, TransportFailure>> + Send + 'a>>;

/// Fetch bytes within the supplied bound and a finite deadline.
/// The built-in HTTP implementation disables redirects, uses a one-second
/// connect timeout, and defaults to a configurable three-second total timeout.
pub trait Fetcher: Send + Sync + 'static {
    fn fetch<'a>(&'a self, url: &'a str, max_body_bytes: usize) -> FetchFuture<'a>;
}

type HintParser = fn(&reqwest::header::HeaderMap) -> RetryAfter;
struct HttpFetcher(reqwest::Client, Option<HintParser>);
impl Fetcher for HttpFetcher {
    // formal: core — Return the pinned HTTP reader with the caller's exact request. | HTTP future boundary | Box pins the reader borrowing this fetcher and the original request URL. | signing_keys::transport::key_fetch_request
    fn fetch<'a>(&'a self, url: &'a str, max_body_bytes: usize) -> FetchFuture<'a> {
        let (url, max_body_bytes) = key_fetch_request(url, max_body_bytes);
        Box::pin(self.read(url, max_body_bytes))
    }
}
impl HttpFetcher {
    // formal: core — Apply the HTTP status, announced length and streamed body limits in order. | HTTP boundary | Reqwest supplies the numeric status and bytes. Only the retry-hint action may read headers. | signing_keys::transport::key_response
    async fn read(&self, url: &str, max_body_bytes: usize) -> Result<Vec<u8>, TransportFailure> {
        let mut response = self.0.get(url).send().await.map_err(request_failure)?;
        match key_response(response.status().as_u16()) {
            KeyResponse::ReadBody => {}
            KeyResponse::ReadRetryHint => {
                let retry_after = self.1.map(|parse| parse(response.headers()));
                return Err(TransportFailure::Transient {
                    cause: TransportCause::Http429,
                    retry_after,
                });
            }
            KeyResponse::Retry(cause) => {
                return Err(TransportFailure::Transient {
                    cause,
                    retry_after: None,
                });
            }
            KeyResponse::Refuse => return Err(TransportFailure::Status),
        }
        if !allows_announced_length(response.content_length(), max_body_bytes as u64) {
            return Err(TransportFailure::Bounds);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(body_failure)? {
            if !allows_key_body_chunk(bytes.len(), chunk.len(), max_body_bytes) {
                return Err(TransportFailure::Bounds);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}
// formal: no decision — Forward the mutex guard, recovering the same guard if poisoned.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
// formal: core — Map the original timeout observation to the corresponding body failure. | HTTP boundary | Reqwest supplies the timeout classification. | signing_keys::transport::key_body_failure
fn body_failure(error: reqwest::Error) -> TransportFailure {
    TransportFailure::Transient {
        cause: key_body_failure(error.is_timeout()),
        retry_after: None,
    }
}
// formal: core — Read every I/O source and classify the observed timeout before connection failure. | HTTP boundary | Reqwest and the error chain supply the observations. connection_source checks the observed I/O kind. | signing_keys::transport::key_request_failure
fn request_failure(error: reqwest::Error) -> TransportFailure {
    use std::error::Error;
    use std::io::ErrorKind;
    let mut source = error.source();
    let mut connection = error.is_connect();
    while let Some(cause) = source {
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            let kind = match error.kind() {
                ErrorKind::ConnectionReset => IoSource::Reset,
                ErrorKind::ConnectionAborted => IoSource::Aborted,
                ErrorKind::NotConnected => IoSource::NotConnected,
                ErrorKind::BrokenPipe => IoSource::BrokenPipe,
                _ => IoSource::Other,
            };
            connection |= connection_source(kind);
        }
        source = cause.source();
    }
    match key_request_failure(error.is_timeout(), connection) {
        Some(cause) => TransportFailure::Transient {
            cause,
            retry_after: None,
        },
        None => TransportFailure::Request,
    }
}

type RefreshResult<K, E> = Option<Result<Arc<K>, (E, RetryAfter)>>;
type Refresh<K, E> = watch::Receiver<RefreshResult<K, E>>;
type PublishRefresh<K, E> = watch::Sender<RefreshResult<K, E>>;
type Entry<K, E> = Arc<Mutex<Cached<K, E>>>;
struct Cached<K, E> {
    keys: Option<(Arc<K>, Instant)>,
    next_refresh: Option<RetryAfter>,
    last_failure: Option<E>,
    flight: Option<Refresh<K, E>>,
}

pub struct Cache<K, E> {
    config: Config,
    fetcher: Arc<dyn Fetcher>,
    parse: fn(&[u8]) -> Result<K, E>,
    transport_error: fn(TransportFailure) -> E,
    entries: Mutex<HashMap<String, Entry<K, E>>>,
}
impl<K: KeySet, E: Clone + Send + Sync + 'static> Cache<K, E> {
    // formal: core — Use the default timeout and leave retry hints unread. | HTTP boundary | The builder applies the timeout policy to the actual client with the indicated parser. | signing_keys::http_policy::key_http_policy
    pub fn new(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
    ) -> Result<Self, reqwest::Error> {
        Self::http(config, parse, transport_error, None, None)
    }
    // formal: core — Use the supplied timeout and leave retry hints unread. | HTTP boundary | The builder applies the timeout policy to the actual client with the indicated parser. | signing_keys::http_policy::key_http_policy
    pub fn new_with_timeout(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        total_timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        Self::http(config, parse, transport_error, Some(total_timeout), None)
    }
    // formal: core — Use the default timeout and supplied hint parser. | HTTP boundary | The builder applies the timeout policy to the actual client with the indicated parser. | signing_keys::http_policy::key_http_policy
    pub fn new_with_retry_after(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        parse_hint: HintParser,
    ) -> Result<Self, reqwest::Error> {
        Self::http(config, parse, transport_error, None, Some(parse_hint))
    }
    // formal: core — Use the supplied timeout and hint parser. | HTTP boundary | The builder applies the timeout policy to the actual client with the indicated parser. | signing_keys::http_policy::key_http_policy
    pub fn new_with_timeout_and_retry_after(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        total_timeout: Duration,
        parse_hint: HintParser,
    ) -> Result<Self, reqwest::Error> {
        Self::http(
            config,
            parse,
            transport_error,
            Some(total_timeout),
            Some(parse_hint),
        )
    }
    // formal: core — Set the proved timeouts and disable redirects before constructing the fetcher. | HTTP boundary | Reqwest applies the policy and supplies the configured client or its build error. | signing_keys::http_policy::key_http_policy
    fn http(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        total_timeout: Option<Duration>,
        parse_hint: Option<HintParser>,
    ) -> Result<Self, reqwest::Error> {
        let KeyHttpPolicy::NoRedirects {
            connect_timeout_seconds,
            total_timeout,
        } = key_http_policy(total_timeout);
        let total_timeout = match total_timeout {
            KeyTotalTimeout::DefaultSeconds(seconds) => Duration::from_secs(seconds),
            KeyTotalTimeout::Explicit(timeout) => timeout,
        };
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(connect_timeout_seconds))
            .timeout(total_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let fetcher = Arc::new(HttpFetcher(client, parse_hint));
        Ok(Self::with_fetcher(config, parse, transport_error, fetcher))
    }
    // formal: no decision — Retain the supplied collaborators and initialize an empty entry map.
    pub fn with_fetcher(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        fetcher: Arc<dyn Fetcher>,
    ) -> Self {
        Self {
            config,
            fetcher,
            parse,
            transport_error,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Look up a key at a caller-validated URL within a Tokio runtime.
    // formal: core — Follow the lookup, completion and flight replacement rules. | lock boundary | Tokio and the key set supply the locked observations. clear_lost_refresh uses the watch receiver's channel comparison to preserve a newer flight. | signing_keys::lookup::plan_lookup
    pub async fn keys_for(&self, url: &str, kid: &str) -> Result<Arc<K>, Outcome<E>> {
        let entry = self.entry(url)?;
        loop {
            let (mut refresh, role) = {
                let mut cache = lock(&entry);
                let now = Instant::now();
                let current = cache
                    .keys
                    .as_ref()
                    .filter(|(_, until)| {
                        key_window_open(
                            until
                                .checked_duration_since(now)
                                .map(|delay| delay.as_nanos()),
                        )
                    })
                    .map(|(keys, _)| (keys, keys.contains(kid)));
                let cooldown = cache
                    .next_refresh
                    .filter(|after| key_window_open(Some(after.remaining().as_nanos())));
                match plan_lookup(
                    current,
                    cache.flight.as_ref(),
                    cooldown,
                    cache.last_failure.as_ref(),
                ) {
                    Lookup::Cached(keys) => return Ok(keys.clone()),
                    Lookup::Join(refresh) => (refresh.clone(), FlightRole::Joiner),
                    Lookup::UnknownKey => return Err(Outcome::UnknownKey),
                    Lookup::Throttled => return Err(Outcome::Throttled),
                    Lookup::Cooldown(error, retry_after) => {
                        return Err(Outcome::Cooldown {
                            error: error.clone(),
                            retry_after,
                        })
                    }
                    Lookup::StartRefresh => {
                        cache.next_refresh = Some(RetryAfter::after(self.config.cooldown));
                        cache.last_failure = None;
                        (self.start(url, &entry, &mut cache), FlightRole::Starter)
                    }
                }
            };
            let result = refresh
                .wait_for(|result| result.is_some())
                .await
                .map(|result| result.as_ref().unwrap().clone());
            let result = result.map_err(|_| {
                let mut cache = lock(&entry);
                if clear_lost_refresh(
                    cache
                        .flight
                        .as_ref()
                        .map(|flight| flight.same_channel(&refresh)),
                ) {
                    cache.flight = None;
                }
                Outcome::FlightLost
            })?;
            let decision = plan_completed_flight(role, RecheckedCache::BeforeRead, result.is_err());
            let decision = if matches!(decision, CompletedFlight::ReadCache) {
                let cache = lock(&entry);
                let observed = cache
                    .keys
                    .as_ref()
                    .filter(|(_, until)| {
                        key_window_open(
                            until
                                .checked_duration_since(Instant::now())
                                .map(|delay| delay.as_nanos()),
                        )
                    })
                    .map(|(keys, _)| (keys.clone(), keys.contains(kid)));
                plan_completed_flight(role, RecheckedCache::Observed(observed), result.is_err())
            } else {
                decision
            };
            match decision {
                CompletedFlight::Cached(keys) => return Ok(keys),
                CompletedFlight::UnknownKey => return Err(Outcome::UnknownKey),
                CompletedFlight::UseResult => {
                    let keys = result
                        .map_err(|(error, retry_after)| Outcome::Refresh { error, retry_after })?;
                    let contains = keys.contains(kid);
                    return completed_key(keys, contains).ok_or(Outcome::UnknownKey);
                }
                CompletedFlight::Retry => {}
                CompletedFlight::ReadCache => {
                    unreachable!("the requested recheck supplied an observation")
                }
            }
            // A successful joiner rechecks the published key set.
        }
    }
    // formal: core — Install the new join receiver before giving its sender to the one refresh task. | Tokio watch and task | The watch clone shares the same channel and spawn owns its sole publication sender. | signing_keys::lookup::prepare_refresh
    fn start(&self, url: &str, entry: &Entry<K, E>, cache: &mut Cached<K, E>) -> Refresh<K, E> {
        let (sender, receiver) = watch::channel(None);
        let (steps, receiver) = prepare_refresh(sender, receiver.clone(), receiver);
        for step in steps {
            match step {
                RefreshStart::InstallReceiver(joined) => cache.flight = Some(joined),
                RefreshStart::SpawnTask(sender) => {
                    // The task owns the refresh independently of every request.
                    tokio::spawn(Self::run_refresh(
                        entry.clone(),
                        self.fetcher.clone(),
                        url.to_owned(),
                        self.config,
                        self.parse,
                        self.transport_error,
                        sender,
                    ));
                }
            }
        }
        receiver
    }

    // formal: core — Bound the fetched material and publish the refresh in the proved order. | lock boundary | The fetcher and parser supply the result. The lock and watch channel carry the original publication. | signing_keys::lookup::plan_refresh_publication
    async fn run_refresh(
        entry: Entry<K, E>,
        fetcher: Arc<dyn Fetcher>,
        url: String,
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        sender: PublishRefresh<K, E>,
    ) {
        let fetched = fetcher.fetch(&url, config.max_body_bytes).await;
        let provider_hint = match &fetched {
            Err(TransportFailure::Transient { retry_after, .. }) => *retry_after,
            _ => None,
        };
        let result = fetched.map_err(transport_error).and_then(|bytes| {
            if !allows_key_body_chunk(0, bytes.len(), config.max_body_bytes) {
                return Err(transport_error(TransportFailure::Bounds));
            }
            parse(&bytes).map(Arc::new)
        });
        let mut cache = lock(&entry);
        let steps = plan_refresh_publication(result.is_ok());
        let mut result = Some(result);
        for step in steps {
            match step {
                RefreshStep::InstallKeys => {
                    let keys = result
                        .as_ref()
                        .and_then(|value| value.as_ref().ok())
                        .expect("successful refresh supplies keys");
                    cache.keys = Some((keys.clone(), Instant::now() + config.ttl));
                }
                RefreshStep::ClearFailure => cache.last_failure = None,
                RefreshStep::UpdateGate => {
                    let gate = cache.next_refresh.expect("refresh has an admission gate");
                    cache.next_refresh = Some(provider_hint.map_or(gate, |hint| gate.later(hint)));
                }
                RefreshStep::RecordFailure => {
                    let error = result
                        .as_ref()
                        .and_then(|value| value.as_ref().err())
                        .expect("failed refresh supplies an error");
                    cache.last_failure = Some(error.clone());
                }
                RefreshStep::Publish => {
                    let gate = cache.next_refresh.expect("refresh publication has a gate");
                    let result = result.take().expect("refresh is published once");
                    sender.send_replace(Some(result.map_err(|error| (error, gate))));
                }
                RefreshStep::ClearFlight => cache.flight = None,
            }
        }
    }
    // formal: core — Check capacity before and after recycling idle endpoints. | lock boundary | The entry map and clocks provide occupancy, owners, pending flights and remaining durations under the existing guards. | signing_keys::lookup::endpoint_full
    fn entry(&self, url: &str) -> Result<Entry<K, E>, Outcome<E>> {
        let mut entries = lock(&self.entries);
        if let Some(entry) = entries.get(url) {
            return Ok(entry.clone());
        }
        if endpoint_full(entries.len(), self.config.max_endpoints) {
            let now = Instant::now();
            entries.retain(|_, entry| {
                if endpoint_referenced(Arc::strong_count(entry)) {
                    return true;
                }
                let cache = lock(entry);
                cache.flight.is_some()
                    || cache
                        .next_refresh
                        .is_some_and(|after| key_window_open(Some(after.remaining().as_nanos())))
                    || cache.keys.as_ref().is_some_and(|(_, until)| {
                        key_window_open(
                            until
                                .checked_duration_since(now)
                                .map(|delay| delay.as_nanos()),
                        )
                    })
            });
            if endpoint_full(entries.len(), self.config.max_endpoints) {
                return Err(Outcome::Capacity);
            }
        }
        let entry = Arc::new(Mutex::new(Cached {
            keys: None,
            next_refresh: None,
            last_failure: None,
            flight: None,
        }));
        entries.insert(url.to_owned(), entry.clone());
        Ok(entry)
    }
}
#[cfg(test)]
#[path = "signing_keys_outage_tests.rs"]
mod outage_tests;
#[cfg(test)]
#[path = "signing_keys_tests.rs"]
mod tests;
