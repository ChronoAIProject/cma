use cma_kit_mongo::read_consumption::{ReadConsumption, ReadDeltas};

#[test]
fn read_consumption_counts_partial_successful_and_saturated_reads() {
    let mut read = ReadConsumption::default();
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 0,
            bytes: 0,
        },
    );
    read.document(11);
    read.document(0);
    read.document(7);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 3,
            bytes: 18,
        },
    );
    read.complete();
    read.complete();
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 0,
            documents: 3,
            bytes: 18,
        },
    );

    let mut read = ReadConsumption {
        documents: u64::MAX,
        bytes: 14,
        completed: true,
    };
    read.document(7);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 0,
            documents: u64::MAX,
            bytes: 21,
        },
    );
    let mut read = ReadConsumption {
        documents: 12,
        bytes: u64::MAX - 1,
        completed: false,
    };
    read.document(5);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 13,
            bytes: u64::MAX,
        },
    );
}
