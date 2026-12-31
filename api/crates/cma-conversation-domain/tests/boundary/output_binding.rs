use cma_conversation_domain::output_binding::{row_proves_dispatch, row_proves_turn};

#[test]
fn the_dispatch_row_names_its_operation() {
    assert!(row_proves_dispatch(true, 4, 4, true, true));
    assert!(!row_proves_dispatch(false, 4, 4, true, true));
    assert!(!row_proves_dispatch(true, 5, 4, true, true));
    assert!(!row_proves_dispatch(true, 4, 4, false, true));
    assert!(!row_proves_dispatch(true, 4, 4, true, false));
}

#[test]
fn the_turn_row_names_its_command() {
    assert!(row_proves_turn(true, 3, Some(3), 3, true));
    assert!(!row_proves_turn(false, 3, Some(3), 3, true));
    assert!(!row_proves_turn(true, 4, Some(3), 3, true));
    assert!(!row_proves_turn(true, 3, Some(4), 3, true));
    assert!(!row_proves_turn(true, 4, Some(4), 3, true));
    assert!(!row_proves_turn(true, 3, None, 3, true));
    assert!(!row_proves_turn(true, 3, Some(3), 3, false));
}
