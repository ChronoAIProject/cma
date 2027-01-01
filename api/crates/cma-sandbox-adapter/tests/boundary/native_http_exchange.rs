use std::{cell::RefCell, future::poll_fn, task::Poll};

use cma_sandbox_adapter::native_http_exchange::{
    drive_connection, native_reply_read, NativeReplyRead,
};

#[test]
fn native_reply_bounds_each_route() {
    assert_eq!(
        native_reply_read(200, false, 8192, 4096),
        NativeReplyRead::Body(8192)
    );
    assert_eq!(
        native_reply_read(299, true, 8192, 4096),
        NativeReplyRead::Body(8192)
    );
    assert_eq!(
        native_reply_read(300, false, 8192, 4096),
        NativeReplyRead::Discard
    );
    assert_eq!(
        native_reply_read(503, false, 8192, 4096),
        NativeReplyRead::DesktopRefusal
    );
    assert_eq!(
        native_reply_read(503, true, 8192, 4096),
        NativeReplyRead::Body(4096)
    );
    assert_eq!(
        native_reply_read(400, true, 1024, 4096),
        NativeReplyRead::Body(1024)
    );
}

#[tokio::test]
async fn connection_completion_runs_the_operation_again() {
    let trace = RefCell::new(Vec::new());
    let mut first_connection = true;
    let connection = poll_fn(|_| {
        trace.borrow_mut().push("connection");
        if std::mem::take(&mut first_connection) {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    });
    let mut first_operation = true;
    let operation = poll_fn(|_| {
        trace.borrow_mut().push("operation");
        if std::mem::take(&mut first_operation) {
            Poll::Pending
        } else {
            Poll::Ready("reply")
        }
    });
    assert_eq!(drive_connection(connection, operation).await, "reply");
    assert_eq!(
        trace.into_inner(),
        ["connection", "operation", "connection", "operation"]
    );
}
