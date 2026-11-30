use axum::{
    extract::Request,
    http::{HeaderValue, Method},
};
use layer1_public::{auth::EffectiveConfigRead, rest::admin::effective_config::PATH};

use super::{identity::VerifiedSubject, permissions::PermissionEvidence};

pub(super) fn proof(verified: &VerifiedSubject) -> Option<EffectiveConfigRead> {
    // Only live introspection establishes expiry and compatible resource
    // authority. Legacy userinfo alone can identify a subject, but it
    // cannot authorize this projection.
    verified.api_expires_at?;
    let PermissionEvidence::Active(names) = &verified.permissions else {
        return None;
    };
    names
        .iter()
        .any(|name| name == crate::permissions::permission::ADMIN_SETTINGS)
        .then(|| EffectiveConfigRead::for_verified_subject(verified.subject.clone()))
}

pub(super) fn cache_control(request: &Request) -> Option<HeaderValue> {
    match request.uri().path() {
        PATH => Some(HeaderValue::from_static("no-store")),
        "/api/v1/account/deletion" if matches!(*request.method(), Method::GET | Method::POST) => {
            Some(HeaderValue::from_static("private, no-store"))
        }
        _ => None,
    }
}

pub(super) fn unsupported_method(request: &Request) -> bool {
    request.uri().path() == PATH && !matches!(*request.method(), Method::GET | Method::HEAD)
}

pub(super) fn attach(
    request: &mut Request,
    proof: Option<EffectiveConfigRead>,
    verified_proxy: bool,
) {
    // Proxy authority is intersected with retained authority. A retained
    // credential's exact grant alone cannot authorize a proxy request.
    if request.uri().path() == PATH && !verified_proxy {
        if let Some(proof) = proof {
            request.extensions_mut().insert(proof);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_and_other_admin_permissions_do_not_attest_settings_access() {
        for (permissions, expected) in [
            (PermissionEvidence::Inactive, false),
            (PermissionEvidence::Active(vec![]), false),
            (
                PermissionEvidence::Active(
                    [
                        "*",
                        "cma:*",
                        "cma:admin",
                        "cma-eg:admin",
                        "cma:admin:settings ",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                ),
                false,
            ),
            (
                PermissionEvidence::Active(vec![
                    crate::permissions::permission::ADMIN_SETTINGS.into()
                ]),
                true,
            ),
        ] {
            let identity = VerifiedSubject {
                subject: layer2_core::SubjectId::new("example-subject"),
                permissions,
                profile: super::super::Profile::default(),
                independent_commands: false,
                api_expires_at: Some(
                    std::time::SystemTime::now() + std::time::Duration::from_secs(60),
                ),
                token_expires_at: None,
                verification: None,
            };
            assert_eq!(proof(&identity).is_some(), expected);
        }
    }
}
