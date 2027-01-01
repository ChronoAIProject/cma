use std::cell::Cell;

use agent_client_protocol_schema::v1::{PermissionOption, PermissionOptionKind};
use cma_runtime_wire::hosted::permission_state::{
    permission_option_lengths_allowed, validate, MAX_OPTIONS, MAX_OPTION_BYTES,
};
use cma_runtime_wire::runtime_failure::WireValueError;

#[test]
fn permission_roster_checks_count_then_each_original_identifier() {
    let option = |id: String| PermissionOption::new(id, "Choice", PermissionOptionKind::AllowOnce);
    assert!(validate(&[]).is_ok());
    let width_at_limit = "é".repeat(MAX_OPTION_BYTES / 2);
    let too_wide = format!("{width_at_limit}x");
    let roster = vec![option(width_at_limit); MAX_OPTIONS];
    assert!(validate(&roster).is_ok());
    let mut crowded = roster.clone();
    crowded.push(option("extra".into()));
    let mut bad_head = roster.clone();
    bad_head[0] = option(too_wide.clone());
    let mut bad_tail = roster;
    bad_tail[MAX_OPTIONS - 1] = option(too_wide);
    for rejected in [crowded, bad_head, bad_tail] {
        assert!(matches!(validate(&rejected), Err(WireValueError::Rejected(reason))
            if reason == "runtime permission retention shape exceeds its bounds"));
    }

    let visited = Cell::new(0);
    let measure = |length: &usize| {
        visited.set(visited.get() + 1);
        *length
    };
    assert!(!permission_option_lengths_allowed(&[0; MAX_OPTIONS + 1], measure));
    assert_eq!(visited.get(), 0);
    assert!(!permission_option_lengths_allowed(&[256, 257, 1], measure));
    assert_eq!(visited.get(), 2);
}
