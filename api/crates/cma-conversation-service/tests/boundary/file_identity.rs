use cma_conversation_service::file_identity::{
    preview_empty, preview_intake, preview_projection, preview_route, preview_sender, preview_size,
    PreviewIntake,
};

const PREVIEW: &str = "/api/v1/agents/{id}/files/content";

#[test]
fn requires_get_and_exact_matched_route() {
    assert!(preview_route("GET", Some(PREVIEW)));
    assert!(!preview_route("HEAD", Some(PREVIEW)));
    assert!(!preview_route("GET", None));
    assert!(!preview_route(
        "GET",
        Some("/api/v1/agents/{id}/files/tree")
    ));
}

#[test]
fn preserves_only_the_original_eligible_proof() {
    let proof = Some("the original");
    assert_eq!(
        preview_projection("GET", Some(PREVIEW), true, 0, proof),
        proof
    );
    assert_eq!(
        preview_projection("GET", Some(PREVIEW), false, 0, proof),
        None
    );
    assert_eq!(
        preview_projection("GET", Some(PREVIEW), true, 1, proof),
        None
    );
    assert_eq!(
        preview_projection::<&str>("GET", Some(PREVIEW), true, 0, None),
        None
    );
}

#[test]
fn encoded_limit_includes_3072_bytes() {
    assert!(preview_size(3072));
    assert!(!preview_size(3073));
}

#[test]
fn intake_preserves_absence_precedence_and_header_limit() {
    assert_eq!(
        preview_intake(false, Some(3073), true, "HEAD", None),
        PreviewIntake::Strip
    );
    assert_eq!(
        preview_intake(true, None, false, "HEAD", None),
        PreviewIntake::Continue
    );
    assert_eq!(
        preview_intake(true, Some(3072), false, "GET", Some(PREVIEW)),
        PreviewIntake::Read
    );
    assert_eq!(
        preview_intake(true, Some(3072), true, "GET", Some(PREVIEW)),
        PreviewIntake::Refuse
    );
    assert_eq!(
        preview_intake(true, Some(3073), false, "GET", Some(PREVIEW)),
        PreviewIntake::Refuse
    );
    assert_eq!(
        preview_intake(true, Some(1), false, "HEAD", Some(PREVIEW)),
        PreviewIntake::Refuse
    );
}

#[test]
fn only_a_successful_zero_byte_read_qualifies() {
    assert!(preview_empty(Some(0)));
    assert!(!preview_empty(Some(1)));
    assert!(!preview_empty(None));
}

#[test]
fn sender_must_match_and_be_live_and_undrained() {
    assert!(preview_sender("member-a", "member-a", 101, 100, false));
    assert!(!preview_sender("member-a", "member-a", 100, 100, false));
    assert!(!preview_sender("member-a", "member-b", 101, 100, false));
    assert!(!preview_sender("member-a", "member-a", 101, 100, true));
}
