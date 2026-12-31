use cma_api_rest::agent_profile_rules::*;

#[test]
fn profile_admission_preserves_owner_and_revision_visibility() {
    let id = b"agp_0123456789abcdef0123456789abcdef";
    let prefix = b"agp_";
    let default = b"agp_default_v2";
    assert!(profile_manage(Ok::<(), u8>(())));
    assert!(!profile_manage(Err(7)));
    assert!(profile_generated_id(id, prefix));
    assert!(!profile_generated_id(id, b"wkp_"));
    assert!(!profile_generated_id(
        b"agp_A123456789abcdef0123456789abcdef",
        prefix
    ));
    assert!(!profile_generated_id(&id[..id.len() - 1], prefix));
    assert!(!profile_generated_id(default, prefix));
    assert!(profile_revision_id(default, prefix, default));
    assert!(profile_revision_id(id, prefix, default));
    assert!(!profile_revision_id(b"agp_default_v1", prefix, default));

    assert!(agent_profile_owned("owner", "owner", false));
    assert!(!agent_profile_owned("owner", "other", false));
    assert!(!agent_profile_owned("owner", "owner", true));
    assert!(agent_profile_revision(
        "owner", "owner", false, false, true, false
    ));
    assert!(agent_profile_revision(
        "owner", "consumer", true, true, false, false
    ));
    assert!(!agent_profile_revision(
        "owner", "consumer", false, true, false, false
    ));
    assert!(!agent_profile_revision(
        "owner", "consumer", true, false, false, false
    ));
    assert!(!agent_profile_revision(
        "owner", "consumer", true, true, true, false
    ));
    assert!(!agent_profile_revision(
        "owner", "owner", true, true, false, true
    ));
}

#[test]
fn profile_store_and_draft_projections_preserve_exact_values() {
    assert_eq!(
        profile_lookup(Ok::<_, u8>(Some("revision"))),
        Ok("revision")
    );
    assert_eq!(
        profile_lookup(Ok::<Option<&str>, u8>(None)),
        Err(ProfileLookupError::Missing)
    );
    assert_eq!(
        profile_lookup::<&str, _>(Err(19)),
        Err(ProfileLookupError::Store(19))
    );
    assert_eq!(profile_first_revision(vec![2, 1]), Some(2));
    assert_eq!(profile_first_revision(Vec::<u32>::new()), None);
    assert_eq!(
        profile_view_parts("profile", Ok::<_, u8>(Some(2))),
        Ok(("profile", Some(2)))
    );
    assert_eq!(
        profile_view_parts("profile", Ok::<Option<u32>, u8>(None)),
        Ok(("profile", None))
    );
    assert_eq!(
        profile_view_parts("profile", Err::<Option<u32>, _>(19)),
        Err(19)
    );
    assert_eq!(
        profile_draft(1, None, Some("description"), "name", "old"),
        Some((2, "name", "description"))
    );
    assert_eq!(
        profile_draft(8, Some("new"), None, "old", "description"),
        Some((9, "new", "description"))
    );
    assert_eq!(
        profile_draft(u64::MAX, None, None, "name", "description"),
        None
    );
    assert_eq!(
        profile_query(Ok::<_, u8>((Some("cursor"), 1u16))),
        Some((Some("cursor"), 1))
    );
    assert_eq!(profile_query(Err::<u16, u8>(22)), None);
}

#[test]
fn workspace_profile_rules_keep_exact_identity_and_revision_visibility() {
    let id = b"wkp_0123456789abcdef0123456789abcdef";
    let reserved = b"wkp_default_v2";
    assert!(profile_generated_id(id, b"wkp_"));
    assert!(!profile_generated_id(id, b"agp_"));
    assert!(!profile_generated_id(reserved, b"wkp_"));
    assert!(profile_revision_id(id, b"wkp_", reserved));
    assert!(profile_revision_id(reserved, b"wkp_", reserved));
    assert!(!profile_revision_id(b"agp_default_v2", b"wkp_", reserved));
    assert!(agent_profile_owned(
        "workspace-owner",
        "workspace-owner",
        false
    ));
    assert!(!agent_profile_owned(
        "workspace-owner",
        "another-owner",
        false
    ));
    assert!(agent_profile_revision(
        "workspace-owner",
        "consumer",
        true,
        true,
        false,
        false
    ));
    assert!(!agent_profile_revision(
        "workspace-owner",
        "consumer",
        true,
        true,
        true,
        false
    ));
    assert!(!agent_profile_revision(
        "workspace-owner",
        "workspace-owner",
        true,
        true,
        false,
        true
    ));
}
