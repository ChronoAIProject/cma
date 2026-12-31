use super::*;

#[test]
fn minute_checkpoint_refuses_replayed_cutoff_and_does_not_backdate_baseline() {
    let source = (3, 11);
    let saved = CheckpointWatermark {
        at: 59,
        source_sequence: 3,
        source_revision: 11,
    };
    assert_eq!(paced_cutoff(59, 0), None);
    assert_eq!(paced_cutoff(60, 0), Some(60));
    assert_eq!(paced_cutoff(119, 0), Some(60));
    assert_eq!(paced_cutoff(120, 0), Some(120));
    assert_eq!(paced_cutoff(86_400, 0), Some(86_400));
    assert_eq!(paced_cutoff(1_767_225_599, 0), Some(1_767_225_540));
    assert_eq!(paced_cutoff(1_767_225_600, 0), Some(1_767_225_600));
    assert_eq!(paced_cutoff(76, 17), None);
    assert_eq!(paced_cutoff(77, 17), Some(60));
    assert_eq!(paced_cutoff(119, 17), Some(60));
    assert_eq!(paced_cutoff(120, 17), Some(60));
    assert_eq!(paced_cutoff(137, 17), Some(120));
    assert_eq!(paced_cutoff(119, 60), None);
    assert_eq!(minute_record_at(73, 60, 0, Some(saved), source), Some(60));
    assert_eq!(
        minute_record_at(
            97,
            60,
            0,
            Some(CheckpointWatermark { at: 60, ..saved }),
            source
        ),
        None
    );
    assert_eq!(minute_record_at(97, 60, 0, Some(saved), (3, 12)), Some(97));
    assert_eq!(minute_record_at(97, 60, 0, None, source), Some(97));
    assert_eq!(minute_record_at(97, 61, 0, None, source), None);
    assert_eq!(minute_record_at(97, 120, 0, None, source), None);
    assert_eq!(minute_record_at(97, 60, 61, None, source), None);
    assert_eq!(minute_record_at(0, 0, 0, None, source), None);
}
