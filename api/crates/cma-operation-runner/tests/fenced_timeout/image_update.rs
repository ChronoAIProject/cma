//! Exercise the ordered port against exact recorded replies.

use std::future::{poll_fn, Future};
use std::sync::Mutex;
use std::task::Poll;

use cma_operation_runner::fenced_timeout::image_update::{
    execute_image_update_target, ImageUpdateTargetPort,
};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    ReadStart,
    ReadOriginalStop,
    SuspendOriginal,
    ReserveStart,
    Boot(u64),
}

struct Recorder {
    retained: Option<u64>,
    stopped: Option<u64>,
    fail_at: Option<Effect>,
    calls: Mutex<Vec<Effect>>,
    suspend_release: Option<Notify>,
}

impl Recorder {
    async fn run(
        retained: Option<u64>,
        stopped: Option<u64>,
        fail_at: Option<Effect>,
        result: Result<u64, Effect>,
        order: &[Effect],
    ) {
        let adapter = Self {
            retained,
            stopped,
            fail_at,
            calls: Mutex::default(),
            suspend_release: None,
        };
        assert_eq!(execute_image_update_target(&adapter).await, result);
        assert_eq!(adapter.calls.into_inner().unwrap(), order);
    }

    fn record(&self, effect: Effect) -> Result<(), Effect> {
        self.calls.lock().unwrap().push(effect);
        if self.fail_at == Some(effect) {
            Err(effect)
        } else {
            Ok(())
        }
    }
}

impl ImageUpdateTargetPort for Recorder {
    type Permit = u64;
    type StoppedProvider = u64;
    type Boot = u64;
    type Error = Effect;

    async fn read_start_target(&self) -> Result<Option<u64>, Effect> {
        self.record(Effect::ReadStart).map(|()| self.retained)
    }

    fn read_original_stop(&self) -> Result<Option<u64>, Effect> {
        self.record(Effect::ReadOriginalStop).map(|()| self.stopped)
    }

    async fn suspend_original(&self) -> Result<(), Effect> {
        self.record(Effect::SuspendOriginal)?;
        if let Some(release) = &self.suspend_release {
            release.notified().await;
        }
        Ok(())
    }

    async fn reserve_start_target(&self) -> Result<u64, Effect> {
        self.record(Effect::ReserveStart).map(|()| 128)
    }

    async fn boot_target(&self, permit: u64) -> Result<u64, Effect> {
        // This effect consumes the returned permit, including an existing permit on replay.
        self.record(Effect::Boot(permit)).map(|()| permit)
    }
}

#[tokio::test]
async fn boot_uses_the_retained_permit_or_confirms_original_stop() {
    use Effect::*;

    Recorder::run(Some(73), None, None, Ok(73), &[ReadStart, Boot(73)]).await;
    Recorder::run(
        None,
        Some(41),
        None,
        Ok(128),
        &[ReadStart, ReadOriginalStop, ReserveStart, Boot(128)],
    )
    .await;
    Recorder::run(
        None,
        None,
        None,
        Ok(128),
        &[
            ReadStart,
            ReadOriginalStop,
            SuspendOriginal,
            ReserveStart,
            Boot(128),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_failed_effect_preserves_its_error_and_prevents_later_effects() {
    use Effect::*;

    let sequence = [
        ReadStart,
        ReadOriginalStop,
        SuspendOriginal,
        ReserveStart,
        Boot(128),
    ];
    for (index, &error) in sequence.iter().enumerate() {
        Recorder::run(None, None, Some(error), Err(error), &sequence[..=index]).await;
    }
    Recorder::run(
        Some(73),
        None,
        Some(Boot(73)),
        Err(Boot(73)),
        &[ReadStart, Boot(73)],
    )
    .await;
}

#[tokio::test]
async fn an_in_flight_suspend_holds_reservation_and_boot() {
    use Effect::*;

    let release = Notify::new();
    let effects = Recorder {
        retained: None,
        stopped: None,
        fail_at: None,
        calls: Mutex::default(),
        suspend_release: Some(release),
    };
    let mut attempt = std::pin::pin!(execute_image_update_target(&effects));
    poll_fn(|context| {
        assert!(attempt.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(
        *effects.calls.lock().unwrap(),
        [ReadStart, ReadOriginalStop, SuspendOriginal]
    );
    effects.suspend_release.as_ref().unwrap().notify_one();

    assert_eq!(attempt.await, Ok(128));
    assert_eq!(
        *effects.calls.lock().unwrap(),
        [
            ReadStart,
            ReadOriginalStop,
            SuspendOriginal,
            ReserveStart,
            Boot(128)
        ]
    );
}
