use cma_core_store::agent_log_segments::reads::range::{segment_page, SegmentPage};

#[test]
fn signed_conversion_and_page_ceiling_precede_the_first_source_read() {
    assert!(matches!(
        segment_page(u64::MAX, 1, 1, 10, 10),
        SegmentPage::Overflow
    ));
    assert!(matches!(
        segment_page(1, u64::MAX, 1, 10, 10),
        SegmentPage::Overflow
    ));
    assert!(matches!(
        segment_page(3, 2, 1, 10, 10),
        SegmentPage::Conflict
    ));
    assert!(matches!(
        segment_page(0, 11, 1, 10, 12),
        SegmentPage::Conflict
    ));
    assert!(matches!(
        segment_page(0, 11, 1, 12, 10),
        SegmentPage::Conflict
    ));
    assert!(matches!(
        segment_page(3, 5, 1, 5, 5),
        SegmentPage::Read { after: 3, end: 4 }
    ));
    assert!(matches!(
        segment_page(3, 5, 2, 5, 5),
        SegmentPage::Read { after: 3, end: 5 }
    ));
    assert!(matches!(
        segment_page(3, 5, 0, 5, 5),
        SegmentPage::Read { after: 3, end: 3 }
    ));
}
