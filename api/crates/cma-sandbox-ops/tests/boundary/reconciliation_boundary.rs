use cma_sandbox_ops::reconciliation_startup_batch;
use cma_sandbox_ops::reconciliation_transient::{classify, provider_error, StartupFailure};
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;
use std::{cell::RefCell, rc::Rc};
use tokio::sync::oneshot;

struct Completion {
    done: bool,
    cancelled: Rc<RefCell<usize>>,
}

impl Drop for Completion {
    fn drop(&mut self) {
        if !self.done {
            *self.cancelled.borrow_mut() += 1;
        }
    }
}

#[tokio::test]
async fn observed_error_closes_admission_and_drains_held_siblings_before_return() {
    let started = Rc::new(RefCell::new(Vec::new()));
    let cancelled = Rc::new(RefCell::new(0));
    let (mut senders, receivers): (Vec<_>, Vec<_>) = (0..12)
        .map(|_| {
            let (send, receive) = oneshot::channel::<Result<bool, &'static str>>();
            (Some(send), receive)
        })
        .unzip();
    let batch = reconciliation_startup_batch::run(
        receivers.into_iter().enumerate(),
        8,
        || false,
        |(id, receive)| {
            let started = started.clone();
            let cancelled = cancelled.clone();
            async move {
                let mut completion = Completion {
                    done: false,
                    cancelled,
                };
                started.borrow_mut().push(id);
                let result = receive.await.unwrap();
                completion.done = true;
                result
            }
        },
    );
    tokio::pin!(batch);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    senders[2]
        .take()
        .unwrap()
        .send(Err("first observed"))
        .unwrap();
    // Poll until the injected error is observed while every sibling is held.
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    senders[0].take().unwrap().send(Ok(false)).unwrap();
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    for sender in senders.iter_mut().take(8).filter_map(Option::take) {
        sender.send(Err("later error")).unwrap();
    }
    let report = batch.await;
    assert_eq!(report.error, Some("first observed"));
    assert_eq!((report.peak, report.settled_prefix), (8, 0));
    assert_eq!((report.started, report.settled, report.deferred), (8, 8, 1));
    assert_eq!(*cancelled.borrow(), 0);
    assert_eq!(started.borrow().len(), 8);
}

fn store_unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("sandbox store write failed".into())
}

#[tokio::test]
async fn only_the_attempts_own_transient_runtime_failure_is_transient() {
    for message in [
        "Kubernetes runtime stream opening timed out",
        "runtime assignment timed out",
    ] {
        let (result, transient) = classify(async {
            Err::<(), _>(provider_error(AdapterError::Unavailable(message.into())))
        })
        .await;
        assert_eq!(transient, Some(StartupFailure::Unavailable), "{message}");
        assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    }
    let (_, transient) = classify(async { Err::<(), _>(store_unavailable()) }).await;
    assert_eq!(transient, None, "a store failure stays fatal");
    for refusal in [
        AdapterError::Rejected("runtime refused adoption".into()),
        AdapterError::OperationIdentityConflict("runtime identity".into()),
    ] {
        let (_, transient) = classify(async { Err::<(), _>(provider_error(refusal)) }).await;
        assert_eq!(
            transient,
            Some(StartupFailure::IdentityRefused),
            "an identity refusal is never transient"
        );
    }
    for refusal in [
        AdapterError::InputAuthorityUnavailable("input authority".into()),
        AdapterError::AtCapacity("no slot".into()),
    ] {
        let (_, transient) = classify(async { Err::<(), _>(provider_error(refusal)) }).await;
        assert_eq!(transient, None, "unrelated runtime refusals stay fatal");
    }
    let (_, transient) = classify(async {
        let _ = provider_error(AdapterError::Unavailable("discarded provider error".into()));
        Err::<(), _>(store_unavailable())
    })
    .await;
    assert_eq!(
        transient, None,
        "a recorded failure only classifies its own return"
    );
    let (result, transient) = classify(async { Ok::<bool, SandboxStoreError>(true) }).await;
    assert_eq!(transient, None);
    assert!(matches!(result, Ok(true)));
}
