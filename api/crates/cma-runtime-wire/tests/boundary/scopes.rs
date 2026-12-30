use cma_runtime_wire::github_repository_scope::{
    GithubRepositoryScope as ModuleScope, GithubRepositoryScopeNeed,
};
use cma_runtime_wire::GithubRepositoryScope;
use GithubRepositoryScopeNeed::{PublicRepo, Repo};

#[test]
fn repository_scope_labels_are_exact() {
    let public: &'static str = PublicRepo.as_str();
    let full: &'static str = Repo.as_str();

    assert_eq!(public.as_bytes(), b"public_repo");
    assert_eq!(full.as_bytes(), b"repo");
}

#[test]
fn repository_scope_membership_uses_exact_tokens_in_any_position() {
    let cases: &[(&[&str], bool, bool)] = &[
        (&[], false, false),
        (&[""], false, false),
        (&["read:org", "other", "read:org"], false, false),
        (
            &["Repo", "REPO", "Public_Repo", "PUBLIC_REPO"],
            false,
            false,
        ),
        (
            &[" repo", "repo ", " public_repo", "public_repo "],
            false,
            false,
        ),
        (
            &["repo:status", "public_repo:read", "repo,public_repo"],
            false,
            false,
        ),
        (
            &["repository", "public-repo", "repo\0", "répo"],
            false,
            false,
        ),
        (&["public_repo"], true, false),
        (&["repo"], true, true),
        (&["public_repo", "public_repo"], true, false),
        (&["repo", "repo"], true, true),
        (&["public_repo", "read:org", "other"], true, false),
        (&["read:org", "public_repo", "other"], true, false),
        (&["read:org", "other", "public_repo"], true, false),
        (&["repo", "read:org", "other"], true, true),
        (&["read:org", "repo", "other"], true, true),
        (&["read:org", "other", "repo"], true, true),
        (&["repo", "read:org", "public_repo"], true, true),
        (&["public_repo", "read:org", "repo"], true, true),
    ];

    for &(scopes, public, full) in cases {
        assert_eq!(PublicRepo.is_satisfied_by(scopes), public, "{scopes:?}");
        assert_eq!(Repo.is_satisfied_by(scopes), full, "{scopes:?}");
    }
}

#[test]
fn repository_scope_serde_preserves_variants_and_required_fields() {
    let variants = [
        (
            PublicRepo,
            r#""public_repo""#,
            concat!(
                r#"{"repository":"fixture-owner/fixture-repo","required_scope":"public_repo","#,
                r#""manage_url":"https://example.invalid/keys/fixture-connection"}"#,
            ),
        ),
        (
            Repo,
            r#""repo""#,
            concat!(
                r#"{"repository":"fixture-owner/fixture-repo","required_scope":"repo","#,
                r#""manage_url":"https://example.invalid/keys/fixture-connection"}"#,
            ),
        ),
    ];

    for (need, tag, json) in variants {
        assert_eq!(serde_json::to_vec(&need).unwrap(), tag.as_bytes());
        assert_eq!(
            serde_json::from_str::<GithubRepositoryScopeNeed>(tag).unwrap(),
            need,
        );

        let scope: GithubRepositoryScope = ModuleScope {
            repository: "fixture-owner/fixture-repo".into(),
            required_scope: need,
            manage_url: "https://example.invalid/keys/fixture-connection".into(),
        };
        assert_eq!(serde_json::to_vec(&scope).unwrap(), json.as_bytes());
        assert_eq!(serde_json::from_str::<ModuleScope>(json).unwrap(), scope);

        let fields: serde_json::Value = serde_json::from_str(json).unwrap();
        for field in ["repository", "required_scope", "manage_url"] {
            let mut missing = fields.clone();
            missing.as_object_mut().unwrap().remove(field).unwrap();
            let error = serde_json::from_value::<ModuleScope>(missing).unwrap_err();
            assert_eq!(error.to_string(), format!("missing field `{field}`"));
        }
        let mut extra = fields;
        extra["unknown"] = serde_json::Value::Null;
        let error = serde_json::from_value::<ModuleScope>(extra).unwrap_err();
        assert_eq!(
            error.to_string(),
            "unknown field `unknown`, expected one of `repository`, `required_scope`, `manage_url`",
        );
    }

    for invalid in ["PublicRepo", "Repo", "repo ", " public_repo", "other"] {
        let error =
            serde_json::from_value::<GithubRepositoryScopeNeed>(invalid.into()).unwrap_err();
        let expected = <serde_json::Error as serde::de::Error>::unknown_variant(
            invalid,
            &["public_repo", "repo"],
        );
        assert_eq!(error.to_string(), expected.to_string());
    }
}
