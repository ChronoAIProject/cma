//! Successful provider calls in a single fresh Open. The writer and reader
//! timestamp the pipe boundaries. The Open task owns the intervals.
use std::cell::RefCell;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub(crate) type WriteClock = Arc<OnceLock<Instant>>;

type Interval = (Instant, Instant);

#[derive(Default)]
struct OpenWait {
    fresh: bool,
    spawn: Option<Interval>,
    initialize: Option<Interval>,
    session: Option<Interval>,
    worktree: Option<Interval>,
}

impl OpenWait {
    fn milliseconds(&self) -> Option<u64> {
        if !self.fresh {
            return None;
        }
        let spans = [self.spawn?, self.initialize?, self.session?];
        let mut total = Duration::ZERO;
        for (from, to) in spans {
            let overlap = self.worktree.map_or(Duration::ZERO, |(start, end)| {
                to.min(end).saturating_duration_since(from.max(start))
            });
            total += to.checked_duration_since(from)?.checked_sub(overlap)?;
        }
        u64::try_from(total.as_millis()).ok()
    }
}

tokio::task_local! {
    static WAIT: RefCell<OpenWait>;
}

pub(crate) async fn measure<T>(open: impl Future<Output = T>) -> (T, Option<u64>) {
    WAIT.scope(RefCell::default(), async {
        let result = open.await;
        (result, WAIT.with(|wait| wait.borrow().milliseconds()))
    })
    .await
}

pub(crate) fn begin_open(previously_started: bool) {
    let _ = WAIT.try_with(|wait| wait.borrow_mut().fresh = !previously_started);
}

pub(crate) fn write_clock() -> Option<WriteClock> {
    WAIT.try_with(|_| Arc::new(OnceLock::new())).ok()
}

pub(crate) fn spawn(from: Instant, to: Instant) {
    let _ = WAIT.try_with(|wait| wait.borrow_mut().spawn = Some((from, to)));
}

pub(crate) fn worktree(from: Instant, to: Instant) {
    let _ = WAIT.try_with(|wait| wait.borrow_mut().worktree = Some((from, to)));
}

pub(crate) fn reply(method: &str, from: Instant, to: Instant) {
    let _ = WAIT.try_with(|wait| {
        let mut wait = wait.borrow_mut();
        match method {
            "initialize" => wait.initialize = Some((from, to)),
            "session/new" => wait.session = Some((from, to)),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_the_unshared_parts_of_completed_provider_calls() {
        let zero = Instant::now();
        let ms = |n| zero + Duration::from_millis(n);
        let mut wait = OpenWait {
            fresh: true,
            spawn: Some((ms(2), ms(7))),
            initialize: Some((ms(12), ms(30))),
            session: Some((ms(40), ms(80))),
            worktree: Some((ms(0), ms(24))),
        };
        assert_eq!(wait.milliseconds(), Some(46));
        wait.worktree = None;
        assert_eq!(wait.milliseconds(), Some(63));
        wait.fresh = false;
        assert_eq!(wait.milliseconds(), None);
        wait.fresh = true;
        wait.session = None;
        assert_eq!(wait.milliseconds(), None);
    }
}
