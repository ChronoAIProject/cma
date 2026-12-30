use cma_trigger::{
    inline_image::{retained_image_reference, retains_image_settings},
    inline_image_rules::inline_image_mode_allowed,
};
use layer2_core::trigger_domain::TriggerInlineTarget;
use serde_json::json;

fn target() -> TriggerInlineTarget {
    serde_json::from_value(json!({
        "image":{"id":"example", "version":"v1", "reference":"saved-pin"},
        "agent":{"reasoning_effort":"high", "permission_mode":"guarded"},
        "workspace":{"repository":{"url":"https://github.com/owner/project","reference":"main"}}
    }))
    .unwrap()
}

#[test]
fn inline_image_uses_only_the_saved_reference_for_the_exact_selection() {
    let mut saved = target();
    let mut supplied = saved.image.clone().unwrap();
    supplied.reference = Some("request-only".into());
    assert_eq!(retained_image_reference(&supplied, None), None);
    assert_eq!(
        retained_image_reference(&supplied, Some(&saved)),
        Some("saved-pin")
    );
    supplied.id = "other".into();
    assert_eq!(retained_image_reference(&supplied, Some(&saved)), None);
    supplied.id = "example".into();
    supplied.version = None;
    assert_eq!(retained_image_reference(&supplied, Some(&saved)), None);
    saved.image.as_mut().unwrap().version = None;
    assert_eq!(
        retained_image_reference(&supplied, Some(&saved)),
        Some("saved-pin")
    );
    saved.image.as_mut().unwrap().reference = None;
    assert_eq!(retained_image_reference(&supplied, Some(&saved)), None);
}

#[test]
fn inline_image_reuse_requires_unchanged_draft_settings() {
    let saved = target();
    let mut requested = saved.clone();
    let retains = |draft: &TriggerInlineTarget| retains_image_settings(Some(draft), Some(&saved));
    assert!(retains(&requested));
    requested.image.as_mut().unwrap().reference = None;
    assert!(retains(&requested));
    requested.image.as_mut().unwrap().reference = Some("different".into());
    assert!(!retains(&requested));
    requested.image.as_mut().unwrap().reference = None;
    requested.agent.system_prompt = "new instruction".into();
    assert!(!retains(&requested));
    requested.agent = saved.agent.clone();
    requested.workspace = None;
    assert!(!retains(&requested));
    requested.workspace = saved.workspace.clone();
    requested.machine_included = true;
    assert!(!retains(&requested));
    assert!(!retains_image_settings(Some(&saved), None));
    assert!(!retains_image_settings(None, Some(&saved)));
    assert!(!inline_image_mode_allowed(true, true));
    assert!(inline_image_mode_allowed(true, false));
    assert!(inline_image_mode_allowed(false, true));
    assert!(inline_image_mode_allowed(false, false));
}
