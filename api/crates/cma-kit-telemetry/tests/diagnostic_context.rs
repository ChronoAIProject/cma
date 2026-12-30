use std::{
    cell::{Cell, RefCell},
    future::{pending, poll_fn, Future},
    panic::{catch_unwind, AssertUnwindSafe},
    pin::pin,
    sync::{
        mpsc::{self, Sender, TryRecvError},
        Arc,
    },
    task::{Context, Poll, Waker},
    thread,
};

use cma_kit_telemetry::diagnostic_context::DiagnosticContext;

#[path = "diagnostic_context/lifecycle.rs"]
mod lifecycle;

fn fields(context: &DiagnosticContext) -> (&str, &str, &'static str, &'static str) {
    (
        &context.route,
        &context.request_hash,
        context.worker,
        context.phase,
    )
}

const DEFAULT_CONTEXT: (&str, &str, &str, &str) = ("none", "none", "unattributed", "unspecified");

fn request_context() -> DiagnosticContext {
    DiagnosticContext {
        route: "/example/{record}".into(),
        request_hash: "Opaque-MiXed".into(),
        worker: "dispatcher",
        phase: "read",
    }
}

#[test]
fn context_defaults_and_updates_are_exact() {
    assert_eq!(fields(&DiagnosticContext::default()), DEFAULT_CONTEXT);
    let first = DiagnosticContext::current();
    let second = DiagnosticContext::current();
    assert_eq!(fields(&first), DEFAULT_CONTEXT);
    assert_eq!(fields(&second), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&first.route, &first.request_hash));
    assert!(!Arc::ptr_eq(&second.route, &second.request_hash));
    assert!(!Arc::ptr_eq(&first.route, &second.route));
    assert!(!Arc::ptr_eq(&first.request_hash, &second.request_hash));
    assert_eq!(
        fields(&DiagnosticContext::background("reader")),
        ("none", "none", "reader", "unspecified")
    );
    let context = request_context();
    let copy = Clone::clone(&context);
    assert_eq!(fields(&copy), fields(&context));
    assert_eq!(
        format!("{context:?}"),
        "DiagnosticContext { route: \"/example/{record}\", request_hash: \"Opaque-MiXed\", worker: \"dispatcher\", phase: \"read\" }"
    );
    assert_eq!(
        fields(&context.clone().with_worker("observer")),
        ("/example/{record}", "Opaque-MiXed", "observer", "read")
    );
    assert_eq!(
        fields(&context.clone().with_phase("write")),
        ("/example/{record}", "Opaque-MiXed", "dispatcher", "write")
    );
    assert_eq!(
        fields(&context),
        ("/example/{record}", "Opaque-MiXed", "dispatcher", "read")
    );
}

#[test]
fn context_construction_preserves_labels_and_sharing() {
    let default: DiagnosticContext = Default::default();
    assert_eq!(fields(&default), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&default.route, &default.request_hash));
    let another = DiagnosticContext::default();
    assert!(!Arc::ptr_eq(&default.route, &another.route));
    assert!(!Arc::ptr_eq(&default.request_hash, &another.request_hash));
    for worker in ["", "none", "unattributed", "  MiXeD λ  "] {
        let background = DiagnosticContext::background(worker);
        assert_eq!(fields(&background), ("none", "none", worker, "unspecified"));
        assert!(!Arc::ptr_eq(&background.route, &background.request_hash));
        assert!(!Arc::ptr_eq(&background.route, &default.route));
        assert!(!Arc::ptr_eq(
            &background.request_hash,
            &default.request_hash
        ));
        let another = DiagnosticContext::background(worker);
        assert!(!Arc::ptr_eq(&background.route, &another.route));
        assert!(!Arc::ptr_eq(
            &background.request_hash,
            &another.request_hash
        ));
    }

    let request = request_context();
    let updated = request.clone().with_phase("").with_worker("  MiXeD  ");
    assert_eq!(
        fields(&updated),
        ("/example/{record}", "Opaque-MiXed", "  MiXeD  ", "")
    );
    let reversed = request.clone().with_worker("  MiXeD  ").with_phase("");
    assert!(same_context(&updated, &reversed));
    assert!(Arc::ptr_eq(&updated.route, &request.route));
    assert!(Arc::ptr_eq(&updated.request_hash, &request.request_hash));
    request.sync_scope(|| {
        assert!(same_context(&DiagnosticContext::current(), &request));
        assert_eq!(
            fields(&DiagnosticContext::background("reader")),
            ("none", "none", "reader", "unspecified")
        );
        assert_eq!(fields(&DiagnosticContext::default()), DEFAULT_CONTEXT);
        assert!(same_context(&DiagnosticContext::current(), &request));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn current_distinguishes_active_context_from_a_fresh_default() {
    let unscoped = DiagnosticContext::current();
    assert_eq!(fields(&unscoped), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&unscoped.route, &unscoped.request_hash));

    let active = DiagnosticContext::default();
    active.sync_scope(|| {
        let seen = DiagnosticContext::current();
        assert_eq!(fields(&seen), DEFAULT_CONTEXT);
        assert!(same_context(&seen, &active));

        let empty = DiagnosticContext {
            route: "".into(),
            request_hash: "".into(),
            worker: "",
            phase: "",
        };
        empty.sync_scope(|| {
            let seen = DiagnosticContext::current();
            assert_eq!(fields(&seen), ("", "", "", ""));
            assert!(same_context(&seen, &empty));
        });
        assert!(same_context(&DiagnosticContext::current(), &active));
    });

    let restored = DiagnosticContext::current();
    assert_eq!(fields(&restored), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&restored.route, &restored.request_hash));
    for previous in [&unscoped, &active] {
        assert!(!Arc::ptr_eq(&restored.route, &previous.route));
        assert!(!Arc::ptr_eq(&restored.request_hash, &previous.request_hash));
    }
}

fn same_context(actual: &DiagnosticContext, expected: &DiagnosticContext) -> bool {
    fields(actual) == fields(expected)
        && Arc::ptr_eq(&actual.route, &expected.route)
        && Arc::ptr_eq(&actual.request_hash, &expected.request_hash)
}

struct ObserveContextOnDrop<'a>(&'a RefCell<Option<DiagnosticContext>>);

impl Drop for ObserveContextOnDrop<'_> {
    fn drop(&mut self) {
        self.0.replace(Some(DiagnosticContext::current()));
    }
}

#[test]
fn async_context_nests_and_restores_through_yield() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
        let result = request_context()
            .scope(async {
                tokio::task::yield_now().await;
                assert_eq!(
                    fields(&DiagnosticContext::current()),
                    ("/example/{record}", "Opaque-MiXed", "dispatcher", "read")
                );
                let spawned = tokio::spawn(async {
                    fields(&DiagnosticContext::current()) == DEFAULT_CONTEXT
                });
                assert!(spawned.await.unwrap());
                let inner = DiagnosticContext::background("reader")
                    .with_phase("flush")
                    .scope(async {
                        tokio::task::yield_now().await;
                        assert_eq!(
                            fields(&DiagnosticContext::current()),
                            ("none", "none", "reader", "flush")
                        );
                        41
                    })
                    .await;
                assert_eq!(fields(&DiagnosticContext::current()).3, "read");
                let observed_on_drop = RefCell::new(None);
                {
                    let mut canceled =
                        pin!(DiagnosticContext::background("canceled").scope(async {
                            let _observe = ObserveContextOnDrop(&observed_on_drop);
                            assert_eq!(fields(&DiagnosticContext::current()).2, "canceled");
                            pending::<()>().await;
                        }));
                    poll_fn(|cx| {
                        assert!(canceled.as_mut().poll(cx).is_pending());
                        assert_eq!(fields(&DiagnosticContext::current()).2, "dispatcher");
                        Poll::Ready(())
                    })
                    .await;
                }
                assert_eq!(
                    fields(&observed_on_drop.into_inner().unwrap()),
                    ("none", "none", "canceled", "unspecified")
                );
                assert_eq!(fields(&DiagnosticContext::current()).2, "dispatcher");
                inner + 1
            })
            .await;
        assert_eq!(result, 42);
        assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
    });
}

#[test]
fn nested_polls_restore_each_caller() {
    let outer = request_context();
    let inner = DiagnosticContext::background("reader").with_phase("poll");
    assert_eq!(fields(&inner), ("none", "none", "reader", "poll"));
    let mut future = pin!(outer.clone().scope(async {
        assert!(same_context(&DiagnosticContext::current(), &outer));
        let mut first = true;
        let result = inner
            .clone()
            .scope(poll_fn(|cx| {
                assert!(same_context(&DiagnosticContext::current(), &inner));
                if first {
                    first = false;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(DiagnosticContext::current())
                }
            }))
            .await;
        assert!(same_context(&DiagnosticContext::current(), &outer));
        result
    }));
    let mut cx = Context::from_waker(Waker::noop());
    let first_caller = DiagnosticContext::background("first");
    assert_eq!(
        fields(&first_caller),
        ("none", "none", "first", "unspecified")
    );
    first_caller.sync_scope(|| {
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(same_context(&DiagnosticContext::current(), &first_caller));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
    let second_caller = DiagnosticContext::background("second");
    assert_eq!(
        fields(&second_caller),
        ("none", "none", "second", "unspecified")
    );
    second_caller.sync_scope(|| {
        let Poll::Ready(result) = future.as_mut().poll(&mut cx) else {
            panic!("second poll must finish");
        };
        assert!(same_context(&result, &inner));
        assert!(same_context(&DiagnosticContext::current(), &second_caller));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn nested_cancellation_drops_each_future_in_its_own_context() {
    let outer = request_context();
    let inner = DiagnosticContext::background("reader").with_phase("cancel");
    let outer_drop = RefCell::new(None);
    let inner_drop = RefCell::new(None);
    let mut future = Box::pin(outer.clone().scope(async {
        let _outer = ObserveContextOnDrop(&outer_drop);
        inner
            .clone()
            .scope(async {
                let _inner = ObserveContextOnDrop(&inner_drop);
                pending::<()>().await;
            })
            .await;
    }));
    let poll_caller = DiagnosticContext::background("poller");
    poll_caller.sync_scope(|| {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(same_context(&DiagnosticContext::current(), &poll_caller));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
    assert!(outer_drop.borrow().is_none());
    assert!(inner_drop.borrow().is_none());

    let drop_caller = DiagnosticContext::background("canceller");
    drop_caller.sync_scope(|| {
        drop(future);
        assert!(same_context(&DiagnosticContext::current(), &drop_caller));
    });
    assert!(same_context(&inner_drop.into_inner().unwrap(), &inner));
    assert!(same_context(&outer_drop.into_inner().unwrap(), &outer));
    assert_eq!(Arc::strong_count(&inner.route), 1);
    assert_eq!(Arc::strong_count(&outer.request_hash), 1);
    assert_eq!(Arc::strong_count(&poll_caller.route), 1);
    assert_eq!(Arc::strong_count(&drop_caller.route), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn scoped_future_keeps_its_context_after_moving_between_threads() {
    struct ObserveDrop(Sender<(&'static str, DiagnosticContext)>);

    impl Drop for ObserveDrop {
        fn drop(&mut self) {
            self.0.send(("drop", DiagnosticContext::current())).unwrap();
        }
    }

    let scoped = request_context();
    let (record, observations) = mpsc::channel();
    let mut future = Box::pin(scoped.clone().scope(async move {
        let _observe = ObserveDrop(record.clone());
        poll_fn(move |_| {
            record.send(("poll", DiagnosticContext::current())).unwrap();
            Poll::<()>::Pending
        })
        .await;
    }));
    assert!(matches!(observations.try_recv(), Err(TryRecvError::Empty)));

    let first = DiagnosticContext::background("first");
    first.sync_scope(|| {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(same_context(&DiagnosticContext::current(), &first));

        // Keep the first caller installed while the other thread polls and drops the future.
        thread::spawn(move || {
            assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
            let second = DiagnosticContext::background("second");
            second.sync_scope(|| {
                let mut cx = Context::from_waker(Waker::noop());
                assert!(future.as_mut().poll(&mut cx).is_pending());
                assert!(same_context(&DiagnosticContext::current(), &second));
            });
            assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);

            let canceller = DiagnosticContext::background("canceller");
            canceller.sync_scope(|| {
                drop(future);
                assert!(same_context(&DiagnosticContext::current(), &canceller));
            });
            assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
        })
        .join()
        .unwrap();
        assert!(same_context(&DiagnosticContext::current(), &first));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);

    for event in ["poll", "poll", "drop"] {
        let (seen, context) = observations.try_recv().unwrap();
        assert_eq!(seen, event);
        assert!(same_context(&context, &scoped), "{event} context");
    }
    assert!(matches!(
        observations.try_recv(),
        Err(TryRecvError::Disconnected)
    ));
    assert_eq!(Arc::strong_count(&scoped.route), 1);
    assert_eq!(Arc::strong_count(&scoped.request_hash), 1);
}

#[test]
fn dropping_unpolled_scope_uses_the_dropping_callers_context() {
    let scoped = request_context();
    let observed = RefCell::new(None);
    let observe = ObserveContextOnDrop(&observed);
    let future = scoped.clone().scope(async move {
        drop(observe);
    });
    assert!(observed.borrow().is_none());

    let caller = DiagnosticContext::background("canceller");
    caller.sync_scope(|| {
        drop(future);
        assert!(same_context(&DiagnosticContext::current(), &caller));
    });
    assert!(same_context(&observed.into_inner().unwrap(), &caller));
    assert_eq!(Arc::strong_count(&scoped.route), 1);
    assert_eq!(Arc::strong_count(&caller.route), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn nested_poll_unwind_restores_the_caller() {
    let caller = request_context();
    let inner = DiagnosticContext::background("reader").with_phase("unwind");
    let outer = DiagnosticContext::background("outer");
    let outer_drop = RefCell::new(None);
    let inner_drop = RefCell::new(None);
    caller.sync_scope(|| {
        let mut future = pin!(outer.clone().scope(async {
            let _outer = ObserveContextOnDrop(&outer_drop);
            assert!(same_context(&DiagnosticContext::current(), &outer));
            inner
                .clone()
                .scope(async {
                    let _inner = ObserveContextOnDrop(&inner_drop);
                    assert!(same_context(&DiagnosticContext::current(), &inner));
                    std::panic::panic_any(41_u8);
                })
                .await;
        }));
        let mut cx = Context::from_waker(Waker::noop());
        let panic = catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(&mut cx)));
        assert_eq!(panic.unwrap_err().downcast_ref::<u8>(), Some(&41));
        assert!(same_context(&DiagnosticContext::current(), &caller));
        let inner_seen = inner_drop.borrow_mut().take().unwrap();
        assert!(same_context(&inner_seen, &inner));
        let outer_seen = outer_drop.borrow_mut().take().unwrap();
        assert!(same_context(&outer_seen, &outer));
    });
    assert!(inner_drop.into_inner().is_none());
    assert!(outer_drop.into_inner().is_none());
    assert_eq!(Arc::strong_count(&inner.route), 1);
    assert_eq!(Arc::strong_count(&outer.request_hash), 1);
    assert_eq!(Arc::strong_count(&caller.route), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn context_oracle_detects_stale_and_copied_labels() {
    let caller = request_context();
    let stale = caller.clone().with_phase("poll");
    assert!(!same_context(&stale, &caller));
    let copied = request_context();
    assert_eq!(fields(&copied), fields(&caller));
    assert!(!same_context(&copied, &caller));
}

#[test]
fn streaming_context_restores_after_callback_and_unwind() {
    let context = request_context();
    let callback_calls = Cell::new(0);
    let unwind_calls = Cell::new(0);
    let (seen, result) = context.sync_scope(|| {
        callback_calls.set(callback_calls.get() + 1);
        assert!(same_context(&DiagnosticContext::current(), &context));
        let inner = DiagnosticContext::background("poll");
        let panic = catch_unwind(AssertUnwindSafe(|| {
            inner.sync_scope(|| {
                unwind_calls.set(unwind_calls.get() + 1);
                assert!(same_context(&DiagnosticContext::current(), &inner));
                std::panic::panic_any(41_u8);
            });
        }));
        assert_eq!(panic.unwrap_err().downcast_ref::<u8>(), Some(&41));
        (DiagnosticContext::current(), [42, 17])
    });
    assert_eq!(callback_calls.get(), 1);
    assert_eq!(unwind_calls.get(), 1);
    assert_eq!(result, [42, 17]);
    assert!(same_context(&seen, &context));
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn sync_scope_restores_the_caller_before_the_result_is_dropped() {
    let caller = DiagnosticContext::background("caller");
    let scoped = request_context();
    let local_drop = RefCell::new(None);
    let result_drop = RefCell::new(None);
    let local = &local_drop;
    let result = ObserveContextOnDrop(&result_drop);
    let expected = &scoped;

    caller.sync_scope(|| {
        let returned = scoped.sync_scope(move || {
            let _observe_local = ObserveContextOnDrop(local);
            assert!(
                same_context(&DiagnosticContext::current(), expected),
                "callback context"
            );
            result
        });
        assert!(same_context(
            &local_drop.borrow_mut().take().unwrap(),
            &scoped
        ));
        assert!(result_drop.borrow().is_none());
        assert!(same_context(&DiagnosticContext::current(), &caller));

        drop(returned);
        assert!(same_context(
            &result_drop.borrow_mut().take().unwrap(),
            &caller
        ));
        assert!(same_context(&DiagnosticContext::current(), &caller));
    });
    assert!(local_drop.into_inner().is_none());
    assert!(result_drop.into_inner().is_none());
    assert_eq!(Arc::strong_count(&scoped.route), 1);
    assert_eq!(Arc::strong_count(&caller.request_hash), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}
