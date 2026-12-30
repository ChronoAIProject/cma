//! Nonblocking transport for bounded MongoDB diagnostic output.
use std::{
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};

/// A bounded, nonblocking producer for MongoDB diagnostic records.
pub struct DiagnosticWriter<T> {
    sender: SyncSender<T>,
    dropped: Arc<AtomicU64>,
}
impl<T: Send + 'static> DiagnosticWriter<T> {
    /// Start a FIFO writer with periodic reports of the cumulative loss count.
    // formal: blocked — Set up the synchronized channel and run its consumer on a named thread. | diagnostic_writer::bounded_writer_delivers_in_order_reports_loss_and_stops_on_close
    pub fn spawn(
        thread_name: &str,
        capacity: usize,
        interval: Duration,
        mut write: impl FnMut(T) + Send + 'static,
        mut report: impl FnMut(u64) + Send + 'static,
    ) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let losses = dropped.clone();
        let _worker = std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                drain(receiver, &losses, interval, &mut write, &mut report);
            })?;
        Ok(Self { sender, dropped })
    }
    /// Try to queue one record without waiting. Return whether the channel accepted it.
    // formal: blocked — Count one loss for each failed try_send, including a disconnected worker. | diagnostic_writer::bounded_writer_delivers_in_order_reports_loss_and_stops_on_close
    pub fn enqueue(&self, record: T) -> bool {
        let accepted = self.sender.try_send(record).is_ok();
        if !accepted {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        accepted
    }
}
// formal: blocked — Receive in FIFO order, report at the monotonic deadline and stop on disconnect. | diagnostic_writer::bounded_writer_delivers_in_order_reports_loss_and_stops_on_close
fn drain<T>(
    receiver: Receiver<T>,
    dropped: &AtomicU64,
    interval: Duration,
    write: &mut impl FnMut(T),
    report: &mut impl FnMut(u64),
) {
    let mut next = Instant::now() + interval;
    loop {
        match receiver.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(record) => write(record),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if Instant::now() >= next {
            report(dropped.load(Ordering::Relaxed));
            next = Instant::now() + interval;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_writer_and_full_queue_never_wait_and_count_each_drop() {
        let (entered, started) = mpsc::channel();
        let (release, resume) = mpsc::channel::<()>();
        let (reported, reports) = mpsc::channel();
        let queue = Arc::new(
            DiagnosticWriter::spawn(
                "diagnostic-writer-test",
                1,
                Duration::from_millis(10),
                move |_: u8| {
                    let _ = entered.send(());
                    let _ = resume.recv();
                },
                move |count| {
                    let _ = reported.send(count);
                },
            )
            .unwrap(),
        );
        queue.enqueue(1);
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        queue.enqueue(2);
        let producer = queue.clone();
        let (done, completed) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for _ in 0..10_000 {
                producer.enqueue(3);
            }
            done.send(()).unwrap();
        });
        let result = completed.recv_timeout(Duration::from_secs(1));
        // Unblock before assertions so a failure cannot leave a stalled fixture.
        drop(release);
        assert!(result.is_ok(), "full queue blocked the callback path");
        thread.join().unwrap();
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 10_000);
        assert_eq!(
            reports.recv_timeout(Duration::from_secs(1)).unwrap(),
            10_000
        );
    }
    #[test]
    fn normal_records_are_delivered_and_disconnected_writer_counts_loss() {
        let (sent, received) = mpsc::channel();
        let queue = DiagnosticWriter::spawn(
            "diagnostic-writer-test",
            2,
            Duration::from_secs(10),
            move |value| sent.send(value).unwrap(),
            |_| {},
        )
        .unwrap();
        queue.enqueue(7);
        assert_eq!(received.recv_timeout(Duration::from_secs(1)).unwrap(), 7);
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 0);
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(receiver);
        let queue = DiagnosticWriter {
            sender,
            dropped: Arc::new(AtomicU64::new(0)),
        };
        queue.enqueue(1);
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 1);
    }
}
