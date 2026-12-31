use cma_core_store::segment_source_points::rules::*;

#[test]
fn source_pages_follow_the_cursor_and_stop_at_the_captured_head() {
    assert_eq!(
        point_page(5, 13, 4, 3, 32),
        PointPage::Read { first: 5, last: 7 }
    );
    assert_eq!(
        point_page(5, 13, 11, 3, 32),
        PointPage::Read {
            first: 12,
            last: 13
        }
    );
    assert_eq!(point_page(5, 13, 13, 3, 32), PointPage::Exhausted);
    assert_eq!(point_page(5, 13, 3, 3, 32), PointPage::Invalid);
    assert_eq!(point_page(5, 13, 14, 3, 32), PointPage::Invalid);
    assert_eq!(point_page(5, 13, 4, 0, 32), PointPage::Invalid);
    assert_eq!(point_page(5, 13, 4, 33, 32), PointPage::Invalid);
    assert_eq!(
        point_page(5, u64::MAX, u64::MAX - 1, 3, 32),
        PointPage::Read {
            first: u64::MAX,
            last: u64::MAX
        }
    );
}
