use cma_conversation_domain::attachment_admission::{
    attachment_fits, attachment_runtime_is_ready, attachment_target_is_ready, valid_attachment_id,
    valid_attachment_key, valid_attachment_media_type, MAX_ATTACHMENT_BYTES,
};
use cma_conversation_domain::lifecycle_states::AgentState;

#[test]
fn a_file_has_twenty_mebibytes_at_most() {
    assert!(attachment_fits(0));
    assert!(attachment_fits(MAX_ATTACHMENT_BYTES));
    assert!(!attachment_fits(MAX_ATTACHMENT_BYTES + 1));
}

#[test]
fn an_upload_key_is_visible_ascii() {
    assert!(valid_attachment_key("k~!"));
    assert!(valid_attachment_key(&"k".repeat(255)));
    for key in ["", "a b", "a\u{7f}", "\u{e9}", &"k".repeat(256)] {
        assert!(!valid_attachment_key(key));
    }
}

#[test]
fn a_retained_id_is_a_lowercase_digest() {
    let digest = "0123456789abcdef".repeat(4);
    assert!(valid_attachment_id(&format!("att_{digest}")));
    for id in [
        String::new(),
        "att_".into(),
        format!("att_{}", digest.to_uppercase()),
        format!("att_{}g", &digest[1..]),
        format!("att_{digest}0"),
        format!("tta_{digest}"),
    ] {
        assert!(!valid_attachment_id(&id));
    }
}

#[test]
fn a_media_type_has_two_names() {
    for value in [
        "a/b",
        "text/plain",
        "application/vnd.x+json",
        "A1!#$&^_.+-/z",
    ] {
        assert!(valid_attachment_media_type(value));
    }
    assert!(valid_attachment_media_type(&format!(
        "a/{}",
        "b".repeat(125)
    )));
    for value in [
        "",
        "/",
        "ab",
        "a/",
        "/b",
        "a/b/c",
        "a//b",
        "a/ b",
        "a/b;c=d",
        "a/\u{e9}",
        &format!("a/{}", "b".repeat(126)),
    ] {
        assert!(!valid_attachment_media_type(value));
    }
}

#[test]
fn an_upload_needs_a_ready_place() {
    for status in [
        AgentState::Ready,
        AgentState::Working,
        AgentState::WaitingApproval,
    ] {
        assert!(attachment_target_is_ready(true, true, true, status, false));
        assert!(!attachment_target_is_ready(true, true, true, status, true));
        assert!(!attachment_target_is_ready(
            false, true, true, status, false
        ));
        assert!(!attachment_target_is_ready(
            true, false, true, status, false
        ));
        assert!(!attachment_target_is_ready(
            true, true, false, status, false
        ));
    }
    for status in [
        AgentState::Starting,
        AgentState::Paused,
        AgentState::Restarting,
        AgentState::Failed,
        AgentState::Deleted,
    ] {
        assert!(!attachment_target_is_ready(true, true, true, status, false));
    }
}

#[test]
fn an_upload_needs_the_recorded_runtime() {
    for bits in 0..16u8 {
        let [boot, installed, credential, restoring] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        assert_eq!(
            attachment_runtime_is_ready(boot, installed, credential, restoring),
            bits == 7
        );
    }
}
