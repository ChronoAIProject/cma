use super::*;
use futures_util::{
    future::{BoxFuture, Shared},
    poll, FutureExt,
};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use tokio::sync::{Notify, Semaphore};

pub(super) struct Guard {
    allowed: AtomicBool,
    pub(super) entered: Notify,
    release: Semaphore,
}

impl Guard {
    pub(super) fn new(allowed: bool, permits: usize) -> Arc<Self> {
        Arc::new(Self {
            allowed: AtomicBool::new(allowed),
            entered: Notify::new(),
            release: Semaphore::new(permits),
        })
    }
}

#[async_trait::async_trait]
impl ConversationInputGuard for Guard {
    async fn check(&self) -> crate::Result<()> {
        self.entered.notify_one();
        self.release.acquire().await.unwrap().forget();
        if self.allowed.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(AdapterError::Rejected("execution authority expired".into()))
        }
    }
}

fn counting_sender(writes: &Arc<AtomicUsize>) -> ConversationInputSender {
    let writes = writes.clone();
    ConversationInputSender::spawn(4, move |_| {
        writes.fetch_add(1, Ordering::AcqRel);
        async { Ok(()) }
    })
}

struct Login(Shared<BoxFuture<'static, ()>>);

#[async_trait::async_trait]
impl ConversationInputGuard for Login {
    async fn check(&self) -> crate::Result<()> {
        self.0.clone().await;
        Ok(())
    }
}

#[async_trait::async_trait]
impl ConversationSettingsSupport for Login {
    fn input_readiness(&self) -> Option<&dyn ConversationInputGuard> {
        Some(self)
    }

    async fn system_prompt_supported(&self) -> bool {
        false
    }
}

#[tokio::test(start_paused = true)]
async fn login_deadline_holds_when_another_reader_completes_login_before_sender_resumes() {
    for elapsed in [1999, 2000, 2100] {
        for busy in [false, true] {
            tokio::spawn(async move {
                let (login, reply) = oneshot::channel::<()>();
                let ready = Arc::new(Login(async move { reply.await.unwrap() }.boxed().shared()));
                let writes = Arc::new(AtomicUsize::new(0));
                let sender = counting_sender(&writes).with_settings_support(ready.clone());
                let mut send = Box::pin(sender.send_classified(ConversationInput::Prompt(vec![])));
                assert!(poll!(&mut send).is_pending());
                sender.send(ConversationInput::Cancel).await.unwrap();
                tokio::time::advance(Duration::from_millis(elapsed)).await;
                login.send(()).unwrap();
                ready.check().await.unwrap();
                if busy {
                    // Force a yield before the sender can poll its receipt timer.
                    while poll!(Box::pin(tokio::task::consume_budget())).is_ready() {}
                }
                let outcome = send.await;
                if elapsed < 2000 {
                    assert!(matches!(outcome, ConversationSendOutcome::WriteConfirmed));
                    assert_eq!(writes.load(Ordering::Acquire), 2);
                } else {
                    assert!(matches!(
                        outcome,
                        ConversationSendOutcome::PreWriteFailure(
                            AdapterError::InputAuthorityUnavailable(_)
                        )
                    ));
                    assert_eq!(writes.load(Ordering::Acquire), 1);
                    sender
                        .send(ConversationInput::Prompt(vec![]))
                        .await
                        .unwrap();
                    assert_eq!(writes.load(Ordering::Acquire), 2);
                }
            })
            .await
            .unwrap();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn guard_deadline_unblocks_stop_even_if_sender_has_not_resumed() {
    for release in [true, false] {
        let guard = Guard::new(true, 0);
        let writes = Arc::new(AtomicUsize::new(0));
        let sender = counting_sender(&writes);
        let mut send =
            Box::pin(sender.send_guarded(ConversationInput::Prompt(vec![]), guard.clone()));
        assert!(poll!(&mut send).is_pending());
        guard.entered.notified().await;
        tokio::time::advance(Duration::from_millis(2100)).await;
        if release {
            guard.release.add_permits(1);
        }
        sender.send(ConversationInput::Cancel).await.unwrap();
        assert_eq!(writes.load(Ordering::Acquire), 1);
        assert!(matches!(
            send.await,
            ConversationSendOutcome::PreWriteFailure(_)
        ));
    }
}

#[tokio::test]
async fn guard_refusal_never_invokes_handler_and_preserves_conversation() {
    let writes = Arc::new(AtomicUsize::new(0));
    let sender = counting_sender(&writes);
    assert!(matches!(
        sender
            .send_guarded(ConversationInput::Cancel, Guard::new(false, 1))
            .await,
        ConversationSendOutcome::PreWriteFailure(AdapterError::Rejected(_))
    ));
    assert_eq!(writes.load(Ordering::Acquire), 0);
    sender.send(ConversationInput::Cancel).await.unwrap();
    assert_eq!(writes.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn queued_input_checks_authority_after_the_previous_writer_finishes() {
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Semaphore::new(0));
    let writes = Arc::new(AtomicUsize::new(0));
    let sender = ConversationInputSender::spawn(2, {
        let entered = entered.clone();
        let release = release.clone();
        let writes = writes.clone();
        move |_| {
            writes.fetch_add(1, Ordering::AcqRel);
            let entered = entered.clone();
            let release = release.clone();
            async move {
                entered.notify_one();
                release.acquire().await.unwrap().forget();
                Ok(())
            }
        }
    });
    let first = tokio::spawn({
        let sender = sender.clone();
        async move { sender.send(ConversationInput::Cancel).await }
    });
    entered.notified().await;
    let guard = Guard::new(true, 1);
    let second = sender.send_guarded(ConversationInput::Cancel, guard.clone());
    tokio::pin!(second);
    tokio::select! {
        biased;
        _ = &mut second => panic!("queued send completed before the writer"),
        _ = tokio::task::yield_now() => {}
    }
    assert_eq!(sender.inner.capacity(), 1);
    guard.allowed.store(false, Ordering::Release);
    release.add_permits(1);
    first.await.unwrap().unwrap();
    assert!(matches!(
        second.await,
        ConversationSendOutcome::PreWriteFailure(_)
    ));
    assert_eq!(writes.load(Ordering::Acquire), 1);
    release.add_permits(1);
    sender.send(ConversationInput::Cancel).await.unwrap();
    assert_eq!(writes.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn timeout_during_guard_cancels_only_that_request_and_unblocks_writer() {
    let writes = Arc::new(AtomicUsize::new(0));
    let sender = counting_sender(&writes);
    let guard = Guard::new(true, 0);
    assert!(matches!(
        sender
            .send_with_deadline(
                ConversationInput::Cancel,
                Some(guard.clone()),
                Duration::from_millis(20)
            )
            .await,
        ConversationSendOutcome::PreWriteFailure(_)
    ));
    // No release of the guard: its future must be cancelled when its recipient
    // disappears, allowing the same ordered writer to process the next input.
    sender.send(ConversationInput::Cancel).await.unwrap();
    assert_eq!(writes.load(Ordering::Acquire), 1);
    guard.release.add_permits(1);
    tokio::task::yield_now().await;
    assert_eq!(writes.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn dropping_send_during_guard_keeps_writer_and_prevents_late_delivery() {
    let writes = Arc::new(AtomicUsize::new(0));
    let sender = counting_sender(&writes);
    let guard = Guard::new(true, 0);
    let send = tokio::spawn({
        let sender = sender.clone();
        let guard = guard.clone();
        async move { sender.send_guarded(ConversationInput::Cancel, guard).await }
    });
    guard.entered.notified().await;
    send.abort();
    assert!(send.await.unwrap_err().is_cancelled());
    guard.release.add_permits(1);
    sender.send(ConversationInput::Cancel).await.unwrap();
    assert_eq!(writes.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn timeout_after_guard_and_handler_invocation_remains_ambiguous() {
    let writes = Arc::new(AtomicUsize::new(0));
    let sender = ConversationInputSender::spawn(1, {
        let writes = writes.clone();
        move |_| {
            writes.fetch_add(1, Ordering::AcqRel);
            std::future::pending::<crate::Result<()>>()
        }
    });
    assert!(matches!(
        sender
            .send_with_deadline(
                ConversationInput::Cancel,
                Some(Guard::new(true, 1)),
                Duration::from_millis(20)
            )
            .await,
        ConversationSendOutcome::Ambiguous(_)
    ));
    assert_eq!(writes.load(Ordering::Acquire), 1);
    tokio::task::yield_now().await;
    assert!(matches!(
        sender.send_classified(ConversationInput::Cancel).await,
        ConversationSendOutcome::PreWriteFailure(_)
    ));
    assert_eq!(writes.load(Ordering::Acquire), 1);
}

struct OpenPermission(AtomicBool);

#[async_trait::async_trait]
impl ConversationSettingsSupport for OpenPermission {
    async fn attach_permission_open(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    async fn system_prompt_supported(&self) -> bool {
        false
    }
}

/// The runtime answers the permission after `reply_after`, or never.
fn permission_sender(
    reply_after: Option<Duration>,
    inputs: &Arc<std::sync::Mutex<Vec<&'static str>>>,
) -> ConversationInputSender {
    let support = Arc::new(OpenPermission(AtomicBool::new(true)));
    let inputs = inputs.clone();
    ConversationInputSender::spawn(4, {
        let support = support.clone();
        move |input| {
            let support = support.clone();
            let permission = matches!(input, ConversationInput::ConfirmPermission);
            inputs
                .lock()
                .unwrap()
                .push(if permission { "permission" } else { "prompt" });
            async move {
                if permission {
                    match reply_after {
                        Some(time) => tokio::time::sleep(time).await,
                        None => std::future::pending().await,
                    }
                    support.0.store(false, Ordering::Release);
                }
                Ok(())
            }
        }
    })
    .with_settings_support(support)
}

#[tokio::test(start_paused = true)]
async fn a_slow_permission_leaves_the_prompt_its_own_time() {
    let inputs = Arc::default();
    let sender = permission_sender(Some(Duration::from_secs(14)), &inputs);
    for _ in 0..2 {
        assert!(matches!(
            sender
                .send_classified(ConversationInput::Prompt(vec![]))
                .await,
            ConversationSendOutcome::WriteConfirmed
        ));
    }
    // The attachment confirms once, and every prompt follows it in order.
    assert_eq!(*inputs.lock().unwrap(), ["permission", "prompt", "prompt"]);
}

#[tokio::test(start_paused = true)]
async fn a_silent_permission_ends_as_not_written_and_retires_the_writer() {
    let inputs = Arc::default();
    let sender = permission_sender(None, &inputs);
    let started = Instant::now();
    assert!(matches!(
        sender
            .send_classified(ConversationInput::Prompt(vec![]))
            .await,
        ConversationSendOutcome::PreWriteFailure(AdapterError::PromptNotWritten(_))
    ));
    assert_eq!(started.elapsed(), Duration::from_secs(15));
    assert_eq!(*inputs.lock().unwrap(), ["permission"]);
    // The unanswered request belongs to this attachment, which must not go on.
    assert_eq!(
        sender.confirm_permission(Guard::new(true, 1)).await,
        PromptAttempt::NotWritten
    );
    assert_eq!(*inputs.lock().unwrap(), ["permission"]);
    assert!(sender.is_closed());
}

struct FormerWriter;

#[async_trait::async_trait]
impl ConversationInputGuard for FormerWriter {
    async fn check(&self) -> crate::Result<()> {
        Err(AdapterError::Rejected("another writer".into()))
    }
}

#[tokio::test(start_paused = true)]
async fn a_former_writer_confirms_no_permission_and_writes_no_prompt() {
    let inputs = Arc::default();
    let sender = permission_sender(Some(Duration::ZERO), &inputs);
    assert!(matches!(
        sender
            .send_guarded(ConversationInput::Prompt(vec![]), Arc::new(FormerWriter))
            .await,
        ConversationSendOutcome::PreWriteFailure(AdapterError::Rejected(_))
    ));
    assert!(inputs.lock().unwrap().is_empty());
    // Nothing was written, so the attachment itself stays usable.
    assert_eq!(
        sender.confirm_permission(Guard::new(true, 1)).await,
        PromptAttempt::Begin
    );
    assert_eq!(*inputs.lock().unwrap(), ["permission"]);
}

struct LateReport(Duration);

#[async_trait::async_trait]
impl ConversationSettingsSupport for LateReport {
    async fn attach_permission_open(&self) -> bool {
        tokio::time::sleep(self.0).await;
        true
    }

    async fn system_prompt_supported(&self) -> bool {
        false
    }
}

#[tokio::test(start_paused = true)]
async fn permission_report_timeout_refuses_without_sending() {
    let writes = Arc::new(AtomicUsize::new(0));
    let absent = counting_sender(&writes);
    assert_eq!(
        absent.confirm_permission(Guard::new(true, 1)).await,
        PromptAttempt::Begin
    );

    let timed_out = counting_sender(&writes)
        .with_settings_support(Arc::new(LateReport(Duration::from_secs(20))));
    assert_eq!(
        timed_out.confirm_permission(Guard::new(true, 1)).await,
        PromptAttempt::NotWritten
    );
    assert_eq!(writes.load(Ordering::Acquire), 0);
}

#[tokio::test(start_paused = true)]
async fn the_report_and_the_permission_share_one_time_limit() {
    for report in [10, 20] {
        let writes = Arc::new(AtomicUsize::new(0));
        let written = writes.clone();
        let sender = ConversationInputSender::spawn(4, move |_| {
            written.fetch_add(1, Ordering::AcqRel);
            std::future::pending()
        })
        .with_settings_support(Arc::new(LateReport(Duration::from_secs(report))));
        let started = Instant::now();
        assert_eq!(
            sender.confirm_permission(Guard::new(true, 1)).await,
            PromptAttempt::NotWritten
        );
        assert_eq!(started.elapsed(), Duration::from_secs(15));
        // Without a report in time nothing is written at all.
        assert_eq!(writes.load(Ordering::Acquire), usize::from(report < 15));
    }
}

#[tokio::test(start_paused = true)]
async fn an_authority_that_ends_behind_earlier_input_writes_no_permission() {
    let inputs = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (held, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let sender = ConversationInputSender::spawn(4, {
        let (inputs, held, release) = (inputs.clone(), held.clone(), release.clone());
        move |input| {
            let earlier = matches!(input, ConversationInput::Cancel);
            inputs.lock().unwrap().push(earlier);
            let (held, release) = (held.clone(), release.clone());
            async move {
                if earlier {
                    held.notify_one();
                    release.notified().await;
                }
                Ok(())
            }
        }
    })
    .with_settings_support(Arc::new(OpenPermission(AtomicBool::new(true))));
    let earlier = tokio::spawn({
        let sender = sender.clone();
        async move { sender.send_classified(ConversationInput::Cancel).await }
    });
    held.notified().await;
    let guard = Guard::new(true, 1);
    let mut permission = Box::pin(sender.confirm_permission(guard.clone()));
    assert!(poll!(&mut permission).is_pending());
    guard.allowed.store(false, Ordering::Release);
    release.notify_one();
    assert_eq!(permission.await, PromptAttempt::NotWritten);
    assert!(matches!(
        earlier.await.unwrap(),
        ConversationSendOutcome::WriteConfirmed
    ));
    assert_eq!(*inputs.lock().unwrap(), [true]);
}
