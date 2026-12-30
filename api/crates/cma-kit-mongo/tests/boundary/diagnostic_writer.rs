use cma_kit_mongo::diagnostics::DiagnosticWriter;
use std::{sync::mpsc, time::Duration};

#[test]
fn bounded_writer_delivers_in_order_reports_loss_and_stops_on_close() {
    let (observed, observations) = mpsc::channel();
    let (release, resume) = mpsc::channel::<()>();
    let (reported, reports) = mpsc::channel();
    let wait = Duration::from_secs(2);
    let writer = DiagnosticWriter::spawn(
        "diagnostic-writer-boundary",
        1,
        Duration::from_millis(10),
        move |value| {
            observed.send(value).unwrap();
            if value == 7 {
                let _ = resume.recv();
            }
        },
        move |dropped| {
            if dropped != 0 {
                let _ = reported.send(dropped);
            }
        },
    )
    .unwrap();
    assert!(writer.enqueue(7));
    assert_eq!(observations.recv_timeout(wait).unwrap(), 7);

    let (sent, accepted) = mpsc::channel();
    let producer = std::thread::spawn(move || {
        sent.send([writer.enqueue(8), writer.enqueue(9)]).unwrap();
        writer
    });
    let result = accepted.recv_timeout(wait);
    // Release the stalled writer before asserting so a blocking regression can exit.
    drop(release);
    assert_eq!(result.unwrap(), [true, false]);
    let writer = producer.join().unwrap();

    assert_eq!(reports.recv_timeout(wait).unwrap(), 1);
    drop(writer);
    assert_eq!(observations.recv_timeout(wait).unwrap(), 8);
    assert_eq!(
        observations.recv_timeout(wait),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}
