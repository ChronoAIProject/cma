use cma_sandbox_adapter::hosted_acp_watch::{ProgressAdmission, ProgressSender};
use tokio::sync::watch;

#[derive(Clone)]
struct Admitted(watch::Sender<u64>);

impl ProgressAdmission<u64> for Admitted {
    type Policy = ();
    type Receiver = watch::Receiver<u64>;
    type Error = ();

    fn reserve_progress(initial: u64, _: &()) -> Result<Self, ()> {
        Ok(Self(watch::channel(initial).0))
    }

    fn replace(&self, value: u64) {
        self.0.send_replace(value);
    }

    fn modify(&self, update: impl FnOnce(&mut u64) -> bool) {
        self.0.send_if_modified(update);
    }

    fn subscribe(&self) -> Self::Receiver {
        self.0.subscribe()
    }

    fn legacy(receiver: watch::Receiver<u64>) -> Self::Receiver {
        receiver
    }
}

#[test]
fn legacy_observer_uses_the_original_sender() {
    let legacy = ProgressSender::<_, Admitted>::new(7, None).unwrap();
    let legacy_receiver = legacy.legacy_receiver().unwrap();
    let same = legacy.observe();
    assert!(legacy_receiver.same_channel(&same));
    legacy.send_replace(13);
    assert_eq!(*legacy_receiver.borrow(), 13);
    let admitted = ProgressSender::<_, Admitted>::new(9, Some(&())).unwrap();
    assert!(admitted.legacy_receiver().is_none());
    let same = admitted.observe();
    admitted.send_if_modified(|seen| {
        *seen += 1;
        true
    });
    assert_eq!(*same.borrow(), 10);
}
