use cma_core_store::sandbox_storage::event_reads::rules::{
    event_head_reached, event_history_step, event_page_length, event_page_limit, event_page_row,
};
use cma_core_store::sandbox_storage::event_reads::{event_sequence_index, verify_contiguous};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};
use mongodb::bson::doc;

fn history(sequences: &[u64], last_seq: u64) -> bool {
    let end = sequences.iter().try_fold(0, |sequence, event| {
        event_history_step(sequence, *event, last_seq)
    });
    end.is_some_and(|sequence| event_head_reached(sequence, last_seq))
}

#[test]
fn a_history_takes_only_the_next_sequence_within_its_head() {
    assert!(history(&[], 0));
    assert!(history(&[1, 2, 3], 3));
    for (sequences, last_seq) in [
        (&[2, 3][..], 3),
        (&[1, 3], 3),
        (&[1, 1, 2], 2),
        (&[1, 2, 3], 2),
        (&[1, 2], 3),
        (&[0, 1], 1),
    ] {
        assert!(!history(sequences, last_seq), "{sequences:?} to {last_seq}");
    }
    assert_eq!(event_history_step(u64::MAX, 0, u64::MAX), None);
}

#[test]
fn only_the_exact_head_is_reached() {
    assert!(event_head_reached(0, 0));
    assert!(event_head_reached(u64::MAX, u64::MAX));
    assert!(!event_head_reached(6, 7));
    assert!(!event_head_reached(8, 7));
}

#[test]
fn a_page_asks_for_one_row_up_to_the_largest_page() {
    assert!(!event_page_limit(0, 100));
    assert!(event_page_limit(1, 100));
    assert!(event_page_limit(100, 100));
    assert!(!event_page_limit(101, 100));
    assert!(!event_page_limit(u16::MAX, 100));
}

#[test]
fn a_page_holds_the_rows_up_to_its_limit_or_the_head() {
    assert_eq!(event_page_length(0, 2, 10), 2);
    assert_eq!(event_page_length(0, 10, 10), 10);
    assert_eq!(event_page_length(0, 11, 10), 10);
    assert_eq!(event_page_length(2, 2, 10), 0);
    assert_eq!(event_page_length(u64::MAX, 2, 10), 0);
    assert_eq!(event_page_length(0, u64::MAX, u16::MAX), 65_535);
}

#[test]
fn a_page_refuses_a_missing_a_repeated_and_an_extra_row() {
    assert!(!event_page_row(u64::MAX, 0, 0));
    assert!(!event_page_row(u64::MAX - 1, 1, 0));
    let page = |after, last_seq, limit, sequences: &[u64]| {
        let events: Vec<_> = sequences
            .iter()
            .map(|seq| SandboxEvent {
                sandbox_id: SandboxId("sbx_1".into()),
                seq: *seq,
                appended_at: "2026-09-05T00:00:00Z".into(),
                kind: SandboxEventKind::Created,
            })
            .collect();
        verify_contiguous(after, last_seq, limit, &events)
    };
    assert_eq!(page(4, 9, 2, &[5, 6]), Ok(()));
    assert_eq!(page(4, 6, 10, &[5, 6]), Ok(()));
    for sequences in [
        &[][..],
        &[5],
        &[6, 7],
        &[5, 7],
        &[5, 5],
        &[6, 5],
        &[5, 6, 7],
    ] {
        assert_eq!(
            page(4, 9, 2, sequences),
            Err(SandboxStoreError::SequenceConflict),
            "{sequences:?}"
        );
    }
}

#[test]
fn the_event_stream_has_one_row_per_sandbox_and_sequence() {
    let index = event_sequence_index();
    assert_eq!(index.keys, doc! { "sandbox_id": 1, "seq": 1 });
    let options = index.options.unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(options.name.as_deref(), Some("sandbox_events_sequence"));
}
