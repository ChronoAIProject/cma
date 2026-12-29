use std::{
    cell::{Cell, RefCell},
    future::{pending, poll_fn, Future},
    panic::{catch_unwind, panic_any, AssertUnwindSafe},
    sync::Arc,
    task::{Context, Poll, Waker},
    thread,
};

use super::{
    fields, request_context, same_context, DiagnosticContext, ObserveContextOnDrop, DEFAULT_CONTEXT,
};

#[test]
fn immediate_completion_drops_the_future_before_returning_its_output() {
    let caller = DiagnosticContext::background("caller");
    let scoped = request_context();
    let polls = Cell::new(0);
    let future_drop = RefCell::new(None);
    let output_drop = RefCell::new(None);
    let local = ObserveContextOnDrop(&future_drop);
    let mut output = Some(ObserveContextOnDrop(&output_drop));
    let expected = &scoped;
    let count = &polls;
    let inner = poll_fn(move |_| {
        let _keep_until_drop = &local;
        count.set(count.get() + 1);
        assert!(same_context(&DiagnosticContext::current(), expected));
        Poll::Ready(output.take().unwrap())
    });
    let mut future = Box::pin(scoped.clone().scope(inner));
    assert_eq!(polls.get(), 0);
    assert!(future_drop.borrow().is_none());
    assert!(output_drop.borrow().is_none());

    caller.sync_scope(|| {
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(result) = future.as_mut().poll(&mut cx) else {
            panic!("an immediately ready future must finish on its first poll");
        };
        assert_eq!(polls.get(), 1);
        assert!(same_context(
            &future_drop.borrow_mut().take().unwrap(),
            &scoped
        ));
        assert!(output_drop.borrow().is_none());
        assert!(same_context(&DiagnosticContext::current(), &caller));

        // Keep the completed future alive until after the caller drops its output.
        drop(result);
        assert!(same_context(
            &output_drop.borrow_mut().take().unwrap(),
            &caller
        ));
        drop(future);
        assert!(same_context(&DiagnosticContext::current(), &caller));
    });
    assert!(future_drop.into_inner().is_none());
    assert!(output_drop.into_inner().is_none());
    assert_eq!(Arc::strong_count(&scoped.route), 1);
    assert_eq!(Arc::strong_count(&caller.request_hash), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn a_second_thread_can_finish_a_pending_scope_without_inheriting_the_first_caller() {
    let scoped = request_context();
    let expected = scoped.clone();
    let mut first_poll = true;
    let mut future = Box::pin(scoped.clone().scope(poll_fn(move |_| {
        let seen = DiagnosticContext::current();
        assert!(same_context(&seen, &expected));
        if first_poll {
            first_poll = false;
            Poll::Pending
        } else {
            Poll::Ready(seen)
        }
    })));

    let first = DiagnosticContext::background("first");
    let result = first.sync_scope(|| {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(same_context(&DiagnosticContext::current(), &first));

        let result = thread::spawn(move || {
            assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
            let second = DiagnosticContext::background("second");
            let result = second.sync_scope(|| {
                let mut cx = Context::from_waker(Waker::noop());
                let Poll::Ready(result) = future.as_mut().poll(&mut cx) else {
                    panic!("second poll must return the context");
                };
                assert!(same_context(&DiagnosticContext::current(), &second));
                result
            });
            assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
            result
        })
        .join()
        .unwrap();
        assert!(same_context(&DiagnosticContext::current(), &first));
        result
    });
    assert!(same_context(&result, &scoped));
    drop(result);
    assert_eq!(Arc::strong_count(&scoped.request_hash), 1);
    assert_eq!(Arc::strong_count(&first.route), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn cancellation_restores_the_caller_even_when_the_pending_future_panics_on_drop() {
    struct PanicOnDrop<'a> {
        observed: &'a RefCell<Option<DiagnosticContext>>,
        panic_on_drop: &'a Cell<bool>,
    }

    impl Drop for PanicOnDrop<'_> {
        fn drop(&mut self) {
            self.observed.replace(Some(DiagnosticContext::current()));
            if self.panic_on_drop.get() {
                panic_any(73_u16);
            }
        }
    }

    let scoped = request_context();
    let observed = RefCell::new(None);
    let polled = RefCell::new(None);
    let poll_observation = &polled;
    let panic_on_drop = Cell::new(false);
    let guard = PanicOnDrop {
        observed: &observed,
        panic_on_drop: &panic_on_drop,
    };
    let mut future = Box::pin(scoped.clone().scope(async move {
        let _guard = guard;
        *poll_observation.borrow_mut() = Some(DiagnosticContext::current());
        pending::<()>().await;
    }));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert!(
        polled
            .borrow_mut()
            .take()
            .is_some_and(|seen| same_context(&seen, &scoped)),
        "inner future must reach Pending under its scoped context"
    );
    assert!(observed.borrow().is_none());
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);

    let caller = DiagnosticContext::background("canceller");
    caller.sync_scope(|| {
        let panic = catch_unwind(AssertUnwindSafe(|| {
            // Arm the panic only for the observed cancellation.
            panic_on_drop.set(true);
            drop(future);
        }))
        .unwrap_err();
        assert_eq!(panic.downcast_ref::<u16>(), Some(&73));
        assert!(same_context(&DiagnosticContext::current(), &caller));
    });
    assert!(same_context(&observed.into_inner().unwrap(), &scoped));
    assert_eq!(Arc::strong_count(&scoped.route), 1);
    assert_eq!(Arc::strong_count(&caller.request_hash), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn callback_unwind_drops_its_captures_before_restoring_the_async_scope() {
    let caller = DiagnosticContext::background("caller");
    let outer = request_context();
    let inner = outer.clone().with_worker("stream").with_phase("write");
    let observed = RefCell::new(None);
    let calls = Cell::new(0);
    let guard = ObserveContextOnDrop(&observed);
    let expected = &inner;
    let count = &calls;
    let mut future = Box::pin(outer.clone().scope(async {
        let panic = catch_unwind(AssertUnwindSafe(|| {
            inner.sync_scope(move || {
                let _guard = guard;
                count.set(count.get() + 1);
                assert!(same_context(&DiagnosticContext::current(), expected));
                panic_any(91_u32);
            });
        }))
        .unwrap_err();
        assert_eq!(panic.downcast_ref::<u32>(), Some(&91));
        assert!(same_context(&DiagnosticContext::current(), &outer));
        DiagnosticContext::current()
    }));

    caller.sync_scope(|| {
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(result) = future.as_mut().poll(&mut cx) else {
            panic!("the outer scope must continue after catching the panic");
        };
        assert!(same_context(&result, &outer));
        assert!(same_context(&DiagnosticContext::current(), &caller));
    });
    drop(future);
    assert_eq!(calls.get(), 1);
    assert!(same_context(&observed.into_inner().unwrap(), &inner));
    assert_eq!(Arc::strong_count(&outer.route), 2);
    assert_eq!(Arc::strong_count(&caller.request_hash), 1);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}
