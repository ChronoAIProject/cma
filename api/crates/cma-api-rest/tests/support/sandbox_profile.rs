use cma_api_rest::sandbox_profile_rules::*;

#[test]
fn sandbox_profile_availability_preserves_all_policy_fields() {
    assert_eq!(
        sandbox_availability(None, (false, 1u8, false)),
        (false, 1, false)
    );
    assert_eq!(
        sandbox_availability(Some((true, 5u8, true)), (false, 1, false)),
        (true, 5, true)
    );
    assert_eq!(
        sandbox_availability(None, (true, 4u8, false)),
        (true, 4, false)
    );
    assert_eq!(
        sandbox_availability(Some((false, 2u8, true)), (true, 4, false)),
        (false, 2, true)
    );
}

#[test]
fn sandbox_profile_drafts_keep_version_metadata_and_availability() {
    assert_eq!(
        sandbox_draft(
            5,
            Some("new"),
            None,
            "old",
            "description",
            None,
            (true, 4u8, false)
        ),
        Some((6, "new", "description", (true, 4, false)))
    );
    assert_eq!(
        sandbox_draft(
            6,
            None,
            Some("new description"),
            "new",
            "description",
            Some((false, 2u8, true)),
            (true, 4, false)
        ),
        Some((7, "new", "new description", (false, 2, true)))
    );
    assert_eq!(
        sandbox_draft(
            u64::MAX,
            None,
            None,
            "old",
            "description",
            Some((false, 2u8, true)),
            (true, 4, false)
        ),
        None
    );
}
