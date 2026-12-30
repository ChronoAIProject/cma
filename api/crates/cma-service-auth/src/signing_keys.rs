//! Endpoint-keyed cache of parsed signing keys with one independent refresh per endpoint.
use self::lookup::{
    completed_key, key_window_open, plan_completed_flight, plan_lookup, plan_refresh_publication,
    CompletedFlight, FlightRole, Lookup, RecheckedCache, RefreshStep,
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

pub(crate) mod lookup;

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
    pub fn new(ttl: Duration, max_endpoints: usize) -> Self {
        Self {
            ttl,
            cooldown: Duration::from_secs(5),
            max_endpoints,
            max_body_bytes: 32_768,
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
    fn fetch<'a>(&'a self, url: &'a str, max_body_bytes: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            let mut response = self.0.get(url).send().await.map_err(request_failure)?;
            if !response.status().is_success() {
                let cause = match response.status().as_u16() {
                    429 => TransportCause::Http429,
                    502 => TransportCause::Http502,
                    503 => TransportCause::Http503,
                    _ => return Err(TransportFailure::Status),
                };
                let retry_after = if cause == TransportCause::Http429 {
                    self.1.map(|parse| parse(response.headers()))
                } else {
                    None
                };
                return Err(TransportFailure::Transient { cause, retry_after });
            }
            if response
                .content_length()
                .is_some_and(|size| size > max_body_bytes as u64)
            {
                return Err(TransportFailure::Bounds);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(body_failure)? {
                if bytes.len().saturating_add(chunk.len()) > max_body_bytes {
                    return Err(TransportFailure::Bounds);
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(bytes)
        })
    }
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
fn body_failure(error: reqwest::Error) -> TransportFailure {
    let cause = if error.is_timeout() {
        TransportCause::BodyTimeout
    } else {
        TransportCause::BodyRead
    };
    TransportFailure::Transient {
        cause,
        retry_after: None,
    }
}
fn request_failure(error: reqwest::Error) -> TransportFailure {
    use std::error::Error;
    use std::io::ErrorKind;
    let mut source = error.source();
    let mut connection = error.is_connect();
    while let Some(cause) = source {
        connection |= cause.downcast_ref::<std::io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotConnected
                    | ErrorKind::BrokenPipe
            )
        });
        source = cause.source();
    }
    if error.is_timeout() || connection {
        TransportFailure::Transient {
            cause: if error.is_timeout() {
                TransportCause::Timeout
            } else {
                TransportCause::Connection
            },
            retry_after: None,
        }
    } else {
        TransportFailure::Request
    }
}

type Refresh<K, E> = watch::Receiver<Option<Result<Arc<K>, (E, RetryAfter)>>>;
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
    pub fn new(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
    ) -> Result<Self, reqwest::Error> {
        Self::new_with_timeout(config, parse, transport_error, Duration::from_secs(3))
    }
    pub fn new_with_timeout(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        total_timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        Self::http(config, parse, transport_error, total_timeout, None)
    }
    pub fn new_with_retry_after(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        parse_hint: HintParser,
    ) -> Result<Self, reqwest::Error> {
        Self::new_with_timeout_and_retry_after(
            config,
            parse,
            transport_error,
            Duration::from_secs(3),
            parse_hint,
        )
    }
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
            total_timeout,
            Some(parse_hint),
        )
    }
    fn http(
        config: Config,
        parse: fn(&[u8]) -> Result<K, E>,
        transport_error: fn(TransportFailure) -> E,
        total_timeout: Duration,
        parse_hint: Option<HintParser>,
    ) -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(1))
            .timeout(total_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self::with_fetcher(
            config,
            parse,
            transport_error,
            Arc::new(HttpFetcher(client, parse_hint)),
        ))
    }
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
    // formal: blocked — Tokio clock, watch and the key store supply observations. plan_lookup, key_window_open, plan_completed_flight and completed_key decide the outcomes. | refresh_and_cooldown_preserve_the_cause_and_later_delay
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
                if cache
                    .flight
                    .as_ref()
                    .is_some_and(|flight| flight.same_channel(&refresh))
                {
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
    fn start(&self, url: &str, entry: &Entry<K, E>, cache: &mut Cached<K, E>) -> Refresh<K, E> {
        let (sender, receiver) = watch::channel(None);
        cache.flight = Some(receiver.clone());
        let (entry, fetcher, url) = (entry.clone(), self.fetcher.clone(), url.to_owned());
        let (config, parse, transport_error) = (self.config, self.parse, self.transport_error);
        // The task owns the refresh; dropping any request cannot cancel it.
        tokio::spawn(async move {
            let mut provider_hint = None;
            let result = async {
                let fetched = fetcher.fetch(&url, config.max_body_bytes).await;
                if let Err(TransportFailure::Transient { retry_after, .. }) = &fetched {
                    provider_hint = *retry_after;
                }
                let bytes = fetched.map_err(transport_error)?;
                if bytes.len() > config.max_body_bytes {
                    return Err(transport_error(TransportFailure::Bounds));
                }
                parse(&bytes).map(Arc::new)
            }
            .await;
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
                        cache.next_refresh =
                            Some(provider_hint.map_or(gate, |hint| gate.later(hint)));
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
        });
        receiver
    }
    fn entry(&self, url: &str) -> Result<Entry<K, E>, Outcome<E>> {
        let mut entries = lock(&self.entries);
        if let Some(entry) = entries.get(url) {
            return Ok(entry.clone());
        }
        if entries.len() >= self.config.max_endpoints {
            let now = Instant::now();
            entries.retain(|_, entry| {
                if Arc::strong_count(entry) > 1 {
                    return true;
                }
                let cache = lock(entry);
                cache.flight.is_some()
                    || cache
                        .next_refresh
                        .is_some_and(|after| !after.remaining().is_zero())
                    || cache.keys.as_ref().is_some_and(|(_, until)| *until > now)
            });
            if entries.len() >= self.config.max_endpoints {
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
