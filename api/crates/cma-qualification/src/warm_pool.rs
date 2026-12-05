//! Warm Pool v2 qualification failpoints.
//!
//! A local qualification client arms one named boundary for one selector. The
//! first operation that reaches the boundary offering that selector, or an alias
//! learned for it, reports its arrival and holds there until the arm is released
//! or dropped, or its hold ends. While it is held, a client may ask it to re-drive
//! its committed step. Each arm holds at most one operation.
//!
//! An operation that offers an armed selector at any boundary makes every
//! identity it offers an alias of that selector, so a later boundary of the same
//! operation that offers only its claim key or Sandbox id still matches.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use layer2_core::warm_pool::WarmPoolPoint;
use tokio::{
    sync::{mpsc, oneshot},
    time::{sleep_until, timeout_at, Instant},
};

/// Most arms one process holds at once.
pub const MAX_ARMS: usize = crate::MAX_ARMS;
/// PE decision D3: the longest explicit hold after an operation arrives.
pub const MAX_HOLD: Duration = Duration::from_secs(180);
/// The hold after arrival when the client names none.
pub const DEFAULT_HOLD: Duration = Duration::from_secs(30);
/// The longest an unreached arm waits: the 900 s candidate prewarm deadline plus a minute.
pub const MAX_REACH_WINDOW: Duration = Duration::from_secs(960);
const MAX_ALIASES: usize = 16;
const LOCK: &str = "warm pool failpoint lock";

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum WarmPoolArmError {
    #[error("failpoint reach window or hold is out of bounds")]
    InvalidLifetime,
    #[error("failpoint selector is empty")]
    EmptySelector,
    #[error("this failpoint is already armed for the selector")]
    AlreadyArmed,
    #[error("qualification checkpoint capacity reached")]
    AtCapacity,
}

/// What the held operation reported at the boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WarmPoolArrival {
    pub point: WarmPoolPoint,
    /// The operation fence the holder carries, when it holds one.
    pub op_fence: Option<u64>,
    /// Every identity the operation offered at the boundary.
    pub selectors: Vec<String>,
}

pub type ReplayFuture<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

/// The held operation's committed step, re-driven on request (FP1: Txn-1).
pub trait Replay: Send + Sync {
    /// Re-drive the step once; `true` when it replayed without error.
    fn replay(&self) -> ReplayFuture<'_>;
}

struct ReplayRequest {
    count: u32,
    reply: oneshot::Sender<u32>,
}

#[derive(Clone, Default)]
pub struct WarmPoolRegistry {
    state: Arc<Mutex<State>>,
    next_id: Arc<AtomicU64>,
}

#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    /// Armed selector to the identities learned for the same operation.
    aliases: HashMap<String, Vec<String>>,
}

struct Entry {
    id: u64,
    point: WarmPoolPoint,
    selector: String,
    expires_at: Instant,
    hold: Duration,
    checkpoint: Option<Checkpoint>,
}

struct Checkpoint {
    reached: oneshot::Sender<WarmPoolArrival>,
    release: oneshot::Receiver<()>,
    replays: mpsc::Receiver<ReplayRequest>,
}

impl State {
    fn retain_live(&mut self, now: Instant) {
        let Self { entries, aliases } = self;
        entries.retain(|entry| entry.expires_at > now);
        aliases.retain(|selector, _| entries.iter().any(|entry| entry.selector == *selector));
    }

    /// An operation that offers an armed selector, or one of its aliases, makes
    /// every selector it offers an alias of that armed selector.
    fn learn(&mut self, selectors: &[&str]) {
        let Self { entries, aliases } = self;
        for entry in entries.iter() {
            let known = aliases.entry(entry.selector.clone()).or_default();
            let offered = selectors.iter().any(|selector| {
                *selector == entry.selector || known.iter().any(|alias| alias == selector)
            });
            if !offered {
                continue;
            }
            for selector in selectors {
                if *selector != entry.selector
                    && !known.iter().any(|alias| alias == selector)
                    && known.len() < MAX_ALIASES
                {
                    known.push((*selector).to_owned());
                }
            }
        }
    }

    fn matches(&self, armed: &str, selectors: &[&str]) -> bool {
        selectors.contains(&armed)
            || self.aliases.get(armed).is_some_and(|known| {
                known
                    .iter()
                    .any(|alias| selectors.contains(&alias.as_str()))
            })
    }
}

/// The registry this process's Warm Pool v2 controllers consult.
pub fn global() -> &'static WarmPoolRegistry {
    static GLOBAL: OnceLock<WarmPoolRegistry> = OnceLock::new();
    GLOBAL.get_or_init(WarmPoolRegistry::default)
}

impl WarmPoolRegistry {
    /// Arm `point` for the operation offering `selector` (or a learned alias)
    /// within `reach_window`. After arrival it holds for `hold`, or
    /// [`DEFAULT_HOLD`] when none is named, unless released first.
    pub fn arm(
        &self,
        point: WarmPoolPoint,
        selector: &str,
        reach_window: Duration,
        hold: Option<Duration>,
    ) -> Result<ArmedWarmPool, WarmPoolArmError> {
        if reach_window.is_zero()
            || reach_window > MAX_REACH_WINDOW
            || hold.is_some_and(|hold| hold.is_zero() || hold > MAX_HOLD)
        {
            return Err(WarmPoolArmError::InvalidLifetime);
        }
        if selector.is_empty() {
            return Err(WarmPoolArmError::EmptySelector);
        }
        let now = Instant::now();
        let mut state = self.state.lock().expect(LOCK);
        state.retain_live(now);
        if state
            .entries
            .iter()
            .any(|entry| entry.point == point && entry.selector == selector)
        {
            return Err(WarmPoolArmError::AlreadyArmed);
        }
        if state.entries.len() >= MAX_ARMS {
            return Err(WarmPoolArmError::AtCapacity);
        }
        let (on_reach, reached) = oneshot::channel();
        let (release, on_release) = oneshot::channel();
        let (replays, on_replay) = mpsc::channel(4);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let expires_at = now + reach_window;
        let hold = hold.unwrap_or(DEFAULT_HOLD);
        state.entries.push(Entry {
            id,
            point,
            selector: selector.to_owned(),
            expires_at,
            hold,
            checkpoint: Some(Checkpoint {
                reached: on_reach,
                release: on_release,
                replays: on_replay,
            }),
        });
        drop(state);
        Ok(ArmedWarmPool {
            registry: self.clone(),
            id,
            point,
            selector: selector.to_owned(),
            reached: tokio::sync::Mutex::new(Some(reached)),
            arrival: Mutex::new(None),
            release: Mutex::new(Some(release)),
            replays,
            expires_at,
            hold,
        })
    }

    /// Called by an operation at `point`; it returns at once unless an arm for
    /// this point names one of `selectors` or an alias of them.
    pub async fn reach(&self, point: WarmPoolPoint, selectors: &[&str], op_fence: Option<u64>) {
        self.reach_replayable(point, selectors, op_fence, None)
            .await;
    }

    /// [`Self::reach`] for an operation that can re-drive its committed step while held.
    pub async fn reach_replayable(
        &self,
        point: WarmPoolPoint,
        selectors: &[&str],
        op_fence: Option<u64>,
        replay: Option<&dyn Replay>,
    ) {
        let Some((checkpoint, resume_at)) = self.take(point, selectors) else {
            return;
        };
        let Checkpoint {
            reached,
            mut release,
            mut replays,
        } = checkpoint;
        let arrival = WarmPoolArrival {
            point,
            op_fence,
            selectors: selectors
                .iter()
                .map(|selector| (*selector).to_owned())
                .collect(),
        };
        if reached.send(arrival).is_err() {
            return;
        }
        let resume = sleep_until(resume_at);
        tokio::pin!(resume);
        loop {
            tokio::select! {
                _ = &mut release => return,
                () = &mut resume => return,
                request = replays.recv() => {
                    let Some(ReplayRequest { count, reply }) = request else {
                        return;
                    };
                    let mut replayed = 0;
                    if let Some(replay) = replay {
                        for _ in 0..count {
                            if replay.replay().await {
                                replayed += 1;
                            }
                        }
                    }
                    let _ = reply.send(replayed);
                }
            }
        }
    }

    /// Teach the arms of `selector` that `aliases` name the same operation, as
    /// learned on another member. Returns how many aliases were new.
    pub fn alias(&self, selector: &str, aliases: &[&str]) -> usize {
        let mut state = self.state.lock().expect(LOCK);
        state.retain_live(Instant::now());
        if !state.entries.iter().any(|entry| entry.selector == selector) {
            return 0;
        }
        let known = state.aliases.entry(selector.to_owned()).or_default();
        let mut added = 0;
        for alias in aliases {
            if !alias.is_empty()
                && *alias != selector
                && !known.iter().any(|existing| existing == alias)
                && known.len() < MAX_ALIASES
            {
                known.push((*alias).to_owned());
                added += 1;
            }
        }
        added
    }

    fn take(&self, point: WarmPoolPoint, selectors: &[&str]) -> Option<(Checkpoint, Instant)> {
        let now = Instant::now();
        let mut state = self.state.lock().expect(LOCK);
        state.retain_live(now);
        state.learn(selectors);
        let index = state.entries.iter().position(|entry| {
            entry.point == point
                && entry.checkpoint.is_some()
                && state.matches(&entry.selector, selectors)
        })?;
        let entry = &mut state.entries[index];
        let checkpoint = entry.checkpoint.take()?;
        Some((checkpoint, now + entry.hold))
    }

    fn remove(&self, id: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.entries.retain(|entry| entry.id != id);
        }
    }
}

/// One arm. Dropping it disarms an unreached boundary or resumes its holder.
pub struct ArmedWarmPool {
    registry: WarmPoolRegistry,
    id: u64,
    point: WarmPoolPoint,
    selector: String,
    reached: tokio::sync::Mutex<Option<oneshot::Receiver<WarmPoolArrival>>>,
    arrival: Mutex<Option<WarmPoolArrival>>,
    release: Mutex<Option<oneshot::Sender<()>>>,
    replays: mpsc::Sender<ReplayRequest>,
    expires_at: Instant,
    hold: Duration,
}

impl ArmedWarmPool {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn point(&self) -> WarmPoolPoint {
        self.point
    }

    pub fn selector(&self) -> &str {
        &self.selector
    }

    /// When the arm can be discarded without cutting its hold short.
    pub fn retire_at(&self) -> Instant {
        self.expires_at + self.hold
    }

    /// The arrival, once an operation reached the boundary.
    pub fn arrival(&self) -> Option<WarmPoolArrival> {
        self.arrival.lock().expect(LOCK).clone()
    }

    /// Wait until the selected operation arrives, `deadline` passes or the arm
    /// expires. A deadline that passes first leaves the arm waiting.
    pub async fn reached(&self, deadline: Instant) -> Option<WarmPoolArrival> {
        if let Some(arrival) = self.arrival() {
            return Some(arrival);
        }
        let mut receiver = self.reached.lock().await;
        if let Some(arrival) = self.arrival() {
            return Some(arrival);
        }
        let pending = Option::as_mut(&mut *receiver)?;
        let outcome = timeout_at(deadline.min(self.expires_at), pending)
            .await
            .ok()?;
        *receiver = None;
        let arrival = outcome.ok()?;
        *self.arrival.lock().expect(LOCK) = Some(arrival.clone());
        Some(arrival)
    }

    /// Ask the held operation to re-drive its committed step `count` times.
    /// `None` when nothing is held here or no answer arrives by `deadline`.
    pub async fn replay(&self, count: u32, deadline: Instant) -> Option<u32> {
        if self.arrival().is_none() {
            return None;
        }
        let (reply, replied) = oneshot::channel();
        self.replays.try_send(ReplayRequest { count, reply }).ok()?;
        timeout_at(deadline, replied).await.ok()?.ok()
    }

    /// Resume the held operation now, or disarm the boundary if nothing arrived.
    /// `false` when the arm was already released.
    pub fn release(&self) -> bool {
        let sender = self.release.lock().expect(LOCK).take();
        self.registry.remove(self.id);
        let Some(sender) = sender else {
            return false;
        };
        let _ = sender.send(());
        true
    }
}

impl Drop for ArmedWarmPool {
    fn drop(&mut self) {
        // The release sender drops with the arm and resumes a held operation.
        self.registry.remove(self.id);
    }
}

#[cfg(test)]
#[path = "warm_pool_tests.rs"]
mod tests;
