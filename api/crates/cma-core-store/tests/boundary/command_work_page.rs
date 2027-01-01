use cma_core_store::agent_command_worker_store::rules::{page_rows, row_is_next, PageRows};

#[test]
fn one_more_row_shows_that_the_page_goes_on() {
    assert_eq!(page_rows(200, 0), PageRows::Complete);
    assert_eq!(page_rows(200, 200), PageRows::Complete);
    assert_eq!(page_rows(200, 201), PageRows::EndsAt(199));
    assert_eq!(page_rows(200, 202), PageRows::TooMany);
    assert_eq!(page_rows(1, 2), PageRows::EndsAt(0));
    assert_eq!(page_rows(1, usize::MAX), PageRows::TooMany);
    assert_eq!(page_rows(0, 1), PageRows::TooMany);
}

#[test]
fn open_commands_follow_each_other() {
    assert!(row_is_next(false, None, "acmd_1"));
    assert!(row_is_next(false, Some("acmd_1"), "acmd_2"));
    assert!(row_is_next(false, Some("acmd_1"), "acmd_10"));
    assert!(!row_is_next(false, Some("acmd_10"), "acmd_1"));
    assert!(!row_is_next(false, Some("acmd_1"), "acmd_1"));
    assert!(!row_is_next(true, None, "acmd_1"));
    assert!(!row_is_next(true, Some("acmd_1"), "acmd_2"));
    for (earlier, later) in [("acmd_Z", "acmd_a"), ("acmd_z", "acmd_ä"), ("", "acmd_1")] {
        assert_eq!(row_is_next(false, Some(earlier), later), earlier < later);
        assert_eq!(row_is_next(false, Some(later), earlier), later < earlier);
    }
}
