use std::sync::Mutex;

use async_trait::async_trait;
use cma_trigger::{
    inline_image::{
        resolve_inline_image, retained_image_reference, retains_image_settings, InlineImageResolver,
    },
    inline_image_rules::{inline_image_mode_allowed, InlineImageFailure},
};
use layer2_core::trigger_domain::{TriggerInlineTarget, TriggerReferenceError};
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

#[derive(Debug, PartialEq, Eq)]
struct ResolutionCall {
    credential: Option<String>,
    id: String,
    version: Option<String>,
    pin: Option<String>,
}

struct RecordingImageResolver {
    calls: Mutex<Vec<ResolutionCall>>,
    response: Result<String, InlineImageFailure>,
}

impl RecordingImageResolver {
    fn record(
        &self,
        credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        pin: Option<&str>,
    ) -> Result<String, InlineImageFailure> {
        self.calls.lock().unwrap().push(ResolutionCall {
            credential: credential.map(str::to_owned),
            id: id.to_owned(),
            version: version.map(str::to_owned),
            pin: pin.map(str::to_owned),
        });
        self.response.clone()
    }
}

#[async_trait]
impl InlineImageResolver for RecordingImageResolver {
    async fn resolve(
        &self,
        credential: Option<&str>,
        id: &str,
        version: Option<&str>,
    ) -> Result<String, InlineImageFailure> {
        self.record(credential, id, version, None)
    }

    async fn resolve_retained(
        &self,
        credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        reference: &str,
    ) -> Result<String, InlineImageFailure> {
        self.record(credential, id, version, Some(reference))
    }
}

#[tokio::test]
async fn inline_image_resolution_dispatches_the_exact_authorized_saved_pin() {
    let saved = target();
    let mut requested = saved.image.clone().unwrap();
    requested.reference = Some("request-only".into());
    let resolver = RecordingImageResolver {
        calls: Mutex::default(),
        response: Ok("resolved-image".into()),
    };

    assert_eq!(
        resolve_inline_image(
            &resolver,
            Some("fixture-credential"),
            &requested,
            Some(&saved)
        )
        .await,
        Ok("resolved-image".into())
    );
    requested.version = None;
    assert_eq!(
        resolve_inline_image(&resolver, None, &requested, Some(&saved)).await,
        Ok("resolved-image".into())
    );
    requested.version = Some("v1".into());
    assert_eq!(
        resolve_inline_image(&resolver, None, &requested, None).await,
        Ok("resolved-image".into())
    );
    assert_eq!(
        *resolver.calls.lock().unwrap(),
        [
            ResolutionCall {
                credential: Some("fixture-credential".into()),
                id: "example".into(),
                version: Some("v1".into()),
                pin: Some("saved-pin".into()),
            },
            ResolutionCall {
                credential: None,
                id: "example".into(),
                version: None,
                pin: None,
            },
            ResolutionCall {
                credential: None,
                id: "example".into(),
                version: Some("v1".into()),
                pin: None,
            },
        ]
    );
}

#[tokio::test]
async fn inline_image_resolution_preserves_each_typed_refusal() {
    const FIELD: &str = "target.inline.image";
    let requested = target().image.unwrap();
    for (failure, expected) in [
        (
            InlineImageFailure::Forbidden,
            TriggerReferenceError::ImageAccessDenied { field: FIELD },
        ),
        (
            InlineImageFailure::AccessDenied,
            TriggerReferenceError::ImageAccessDenied { field: FIELD },
        ),
        (
            InlineImageFailure::SignInRequired,
            TriggerReferenceError::ImageSignInRequired { field: FIELD },
        ),
        (
            InlineImageFailure::SelectionUnsupported,
            TriggerReferenceError::ImageSelectionUnsupported { field: FIELD },
        ),
        (
            InlineImageFailure::Unavailable,
            TriggerReferenceError::Unavailable { field: FIELD },
        ),
    ] {
        let resolver = RecordingImageResolver {
            calls: Mutex::default(),
            response: Err(failure),
        };
        assert_eq!(
            resolve_inline_image(&resolver, None, &requested, None).await,
            Err(expected)
        );
        assert_eq!(resolver.calls.lock().unwrap().len(), 1);
    }
}
