use std::future::Future;

// formal: blocked — Await whichever of the supplied shutdown signals arrives first. | startup_timing_boundary::either_shutdown_input_unblocks_waiting
pub async fn wait(ctrl_c: impl Future<Output = ()>, terminate: impl Future<Output = ()>) {
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
