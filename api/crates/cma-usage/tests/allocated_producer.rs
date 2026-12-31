use cma_usage::allocated_producer_rules::*;

#[test]
fn retains_original_producer_binding() {
    let [keep, read] = producer_bind_steps(true);
    assert!(matches!(keep, ProducerBindStep::Keep));
    assert!(matches!(read, ProducerBindStep::ReadBack));
    let [insert, read] = producer_bind_steps(false);
    assert!(matches!(insert, ProducerBindStep::Insert));
    assert!(matches!(read, ProducerBindStep::ReadBack));
    assert_eq!(producer_insert_outcome(17u64, false), Err(17));
    assert_eq!(producer_insert_outcome(27u64, true), Ok(()));

    let mut row = ProducerRecord {
        version: 1,
        destination: "destination",
        forbidden: false,
    };
    assert_eq!(producer_readback(row, "destination"), Some(false));
    row = ProducerRecord {
        version: 1,
        destination: "destination",
        forbidden: true,
    };
    assert_eq!(producer_readback(row, "destination"), Some(true));
    row = ProducerRecord {
        version: 2,
        destination: "destination",
        forbidden: true,
    };
    assert_eq!(producer_readback(row, "destination"), None);
    row = ProducerRecord {
        version: 1,
        destination: "other",
        forbidden: false,
    };
    assert_eq!(producer_readback(row, "destination"), None);
}
