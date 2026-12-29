use cma_am_mongo_primitives::transactions::{
    commit_with, CommitFailure, CommitOperation, CommitResolution,
};
use std::{
    collections::VecDeque,
    future::{pending, Future},
    pin::pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy, Debug)]
enum Reply {
    Succeeded,
    Unknown,
    Transient,
    Failed,
}

#[derive(Debug)]
struct AttemptError(usize);

struct Script {
    replies: VecDeque<Reply>,
    calls: Arc<AtomicUsize>,
    defer_replies: bool,
}

impl Script {
    fn new(replies: impl IntoIterator<Item = Reply>) -> Self {
        Self {
            replies: replies.into_iter().collect(),
            calls: Arc::new(AtomicUsize::new(0)),
            defer_replies: false,
        }
    }
}

impl CommitOperation for Script {
    type Error = AttemptError;

    fn commit(&mut self) -> impl Future<Output = Result<(), CommitFailure<AttemptError>>> + Send {
        let attempt = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        async move {
            if self.defer_replies {
                tokio::task::yield_now().await;
            }
            let error = AttemptError(attempt);
            match self.replies.pop_front().expect("script exhausted") {
                Reply::Succeeded => Ok(()),
                Reply::Unknown => Err(CommitFailure::Unknown(error)),
                Reply::Transient => Err(CommitFailure::Transient(error)),
                Reply::Failed => Err(CommitFailure::Failed(error)),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Yielded,
    Committed,
    Retry(usize),
    Unknown(usize),
    Failed(usize),
}

type Trace = Vec<(usize, Event)>;

fn poll_commit(operation: &mut Script, poll_limit: usize) -> Trace {
    let calls = Arc::clone(&operation.calls);
    let mut future = pin!(commit_with(operation));
    let mut context = Context::from_waker(Waker::noop());
    let mut trace = Vec::new();
    for _ in 0..poll_limit {
        let event = match future.as_mut().poll(&mut context) {
            Poll::Pending => Event::Yielded,
            Poll::Ready(CommitResolution::Committed) => Event::Committed,
            Poll::Ready(CommitResolution::Retry(AttemptError(call))) => Event::Retry(call),
            Poll::Ready(CommitResolution::Unknown(AttemptError(call))) => Event::Unknown(call),
            Poll::Ready(CommitResolution::Failed(AttemptError(call))) => Event::Failed(call),
        };
        let terminal = event != Event::Yielded;
        trace.push((calls.load(Ordering::Relaxed), event));
        if terminal {
            break;
        }
    }
    trace
}

fn first_difference<T: PartialEq>(expected: &[T], observed: &[T]) -> Option<usize> {
    (0..expected.len().max(observed.len()))
        .find(|&index| expected.get(index) != observed.get(index))
}

#[tokio::test]
async fn explore_commit_reply_order() {
    let mut queue = VecDeque::from([Vec::new()]);
    let mut terminal_cases = 0;
    while let Some(prefix) = queue.pop_front() {
        let call = prefix.len() + 1;
        for (reply, terminal) in [
            (Reply::Succeeded, Event::Committed),
            (
                Reply::Transient,
                if call == 1 {
                    Event::Retry(1)
                } else {
                    Event::Unknown(call)
                },
            ),
            (
                Reply::Failed,
                if call == 1 {
                    Event::Failed(1)
                } else {
                    Event::Unknown(call)
                },
            ),
            (Reply::Unknown, Event::Unknown(5)),
        ] {
            let mut replies = prefix.clone();
            replies.push(reply);
            if matches!(reply, Reply::Unknown) && call < 5 {
                queue.push_back(replies);
                continue;
            }
            let mut expected: Trace = (1..call).map(|index| (index, Event::Yielded)).collect();
            expected.push((call, terminal));
            let script = || Script::new(replies.iter().copied().chain([Reply::Succeeded]));
            let mut operation = script();
            let observed = poll_commit(&mut operation, 6);
            assert_eq!(
                first_difference(&expected, &observed),
                None,
                "shortest failing reply sequence {replies:?}, observed {observed:?}, expected {expected:?}",
            );

            let mut operation = script();
            operation.defer_replies = true;
            let expected: Trace = expected
                .into_iter()
                .flat_map(|(call, event)| [(call, Event::Yielded), (call, event)])
                .collect();
            let observed = poll_commit(&mut operation, 11);
            assert_eq!(
                first_difference(&expected, &observed),
                None,
                "shortest deferred reply sequence {replies:?}, observed {observed:?}, expected {expected:?}",
            );
            terminal_cases += 1;
        }
    }
    assert_eq!(terminal_cases, 16);
}

#[tokio::test]
async fn order_control_detects_lost_uncertainty() {
    let expected = vec![(1, Event::Yielded), (2, Event::Unknown(2))];
    let mut operation = Script::new([Reply::Unknown, Reply::Failed]);
    // Drop the yielded future and restart it on the same operation.
    let mut observed = poll_commit(&mut operation, 1);
    observed.extend(poll_commit(&mut operation, 6));
    assert_eq!(observed, vec![(1, Event::Yielded), (2, Event::Failed(2))]);
    assert_eq!(first_difference(&expected, &observed), Some(1));
}

#[tokio::test]
async fn order_control_detects_a_sixth_attempt() {
    let expected = vec![
        (1, Event::Yielded),
        (2, Event::Yielded),
        (3, Event::Yielded),
        (4, Event::Yielded),
        (5, Event::Unknown(5)),
    ];
    let mut operation = Script::new([Reply::Unknown; 5].into_iter().chain([Reply::Succeeded]));
    let mut observed = poll_commit(&mut operation, 6);
    assert_eq!(observed, expected);
    // Start a second commit future after the terminal result.
    let extra = poll_commit(&mut operation, 6);
    assert_eq!(extra, vec![(6, Event::Committed)]);
    observed.extend(extra);
    assert_eq!(first_difference(&expected, &observed), Some(5));
}

#[tokio::test]
async fn dropping_during_yield_stops_calls() {
    let mut operation = Script::new([Reply::Unknown, Reply::Succeeded]);
    let calls = Arc::clone(&operation.calls);
    {
        let mut pending = pin!(commit_with(&mut operation));
        let mut context = Context::from_waker(Waker::noop());
        assert!(pending.as_mut().poll(&mut context).is_pending());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }
    tokio::task::yield_now().await;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(matches!(operation.replies.front(), Some(Reply::Succeeded)));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LifetimeEvent {
    Started(usize),
    UnknownDropped(usize),
    GuardDropped,
}

struct DropEvent<'a>(&'a Mutex<Vec<LifetimeEvent>>, LifetimeEvent);

impl Drop for DropEvent<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(self.1);
    }
}

struct PendingRetry<'a> {
    events: &'a Mutex<Vec<LifetimeEvent>>,
    calls: usize,
    pending_call: usize,
    release_guard_early: bool,
}

impl<'a> CommitOperation for PendingRetry<'a> {
    type Error = DropEvent<'a>;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        use LifetimeEvent::{GuardDropped, Started, UnknownDropped};

        self.calls += 1;
        self.events.lock().unwrap().push(Started(self.calls));
        if self.calls < self.pending_call {
            let error = DropEvent(self.events, UnknownDropped(self.calls));
            return Err(CommitFailure::Unknown(error));
        }
        let guard = DropEvent(self.events, GuardDropped);
        let _in_flight = (!self.release_guard_early).then_some(guard);
        pending().await
    }
}

fn retry_lifetimes(pending_call: usize, release_guard_early: bool) -> Vec<Vec<LifetimeEvent>> {
    let events = Mutex::new(Vec::new());
    let mut trace = Vec::new();
    {
        let mut operation = PendingRetry {
            events: &events,
            calls: 0,
            pending_call,
            release_guard_early,
        };
        let mut commit = pin!(commit_with(&mut operation));
        let mut context = Context::from_waker(Waker::noop());
        // The last two polls observe the same in-flight driver call.
        for _ in 0..=pending_call {
            assert!(commit.as_mut().poll(&mut context).is_pending());
            trace.push(events.lock().unwrap().clone());
        }
    }
    trace.push(events.into_inner().unwrap());
    trace
}

fn expected_retry_lifetimes(pending_call: usize) -> Vec<Vec<LifetimeEvent>> {
    use LifetimeEvent::{GuardDropped, Started, UnknownDropped};

    let mut trace = Vec::new();
    let mut events = Vec::new();
    for call in 1..pending_call {
        events.push(Started(call));
        trace.push(events.clone());
        events.push(UnknownDropped(call));
    }
    events.push(Started(pending_call));
    trace.push(events.clone());
    trace.push(events.clone());
    events.push(GuardDropped);
    trace.push(events);
    trace
}

#[tokio::test]
async fn cancelling_an_in_flight_initial_commit_drops_its_guard_once() {
    use LifetimeEvent::{GuardDropped, Started};

    let events = Mutex::new(Vec::new());
    let mut operation = PendingRetry {
        events: &events,
        calls: 0,
        pending_call: 1,
        release_guard_early: false,
    };
    {
        let mut commit = pin!(commit_with(&mut operation));
        let mut context = Context::from_waker(Waker::noop());
        assert!(commit.as_mut().poll(&mut context).is_pending());
        assert_eq!(*events.lock().unwrap(), [Started(1)]);
    }
    assert_eq!(operation.calls, 1);
    assert_eq!(*events.lock().unwrap(), [Started(1), GuardDropped]);
}

#[tokio::test]
async fn cancelling_an_in_flight_retry_drops_its_guard_once() {
    for attempt in 2..=5 {
        assert_eq!(
            retry_lifetimes(attempt, false),
            expected_retry_lifetimes(attempt)
        );
    }
}

#[tokio::test]
async fn cancelling_at_the_retry_yield_drops_the_unknown_without_a_second_call() {
    use LifetimeEvent::{Started, UnknownDropped};

    for last in 1..=4 {
        let events = Mutex::new(Vec::new());
        let mut operation = PendingRetry {
            events: &events,
            calls: 0,
            pending_call: 5,
            release_guard_early: false,
        };
        let mut expected = Vec::new();
        {
            let mut commit = pin!(commit_with(&mut operation));
            let mut context = Context::from_waker(Waker::noop());
            for call in 1..=last {
                expected.push(Started(call));
                assert!(commit.as_mut().poll(&mut context).is_pending());
                assert_eq!(*events.lock().unwrap(), expected);
                expected.push(UnknownDropped(call));
            }
        }
        tokio::task::yield_now().await;
        assert_eq!(operation.calls, last);
        assert_eq!(*events.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn dropping_an_unpolled_commit_starts_no_call() {
    let mut operation = Script::new([Reply::Succeeded]);
    let calls = Arc::clone(&operation.calls);
    let future = commit_with(&mut operation);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    drop(future);
    tokio::task::yield_now().await;
    assert_eq!(operation.calls.load(Ordering::Relaxed), 0);
    assert!(matches!(operation.replies.front(), Some(Reply::Succeeded)));
}

#[tokio::test]
async fn cancellation_control_detects_early_guard_release() {
    use LifetimeEvent::{GuardDropped, Started, UnknownDropped};

    let expected = expected_retry_lifetimes(2);
    let observed = retry_lifetimes(2, true);
    assert_eq!(
        observed[1],
        [Started(1), UnknownDropped(1), Started(2), GuardDropped]
    );
    assert_eq!(observed[2], observed[1]);
    assert_eq!(observed[3], observed[1]);
    assert_eq!(first_difference(&expected, &observed), Some(1));
}
