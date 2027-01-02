use cma_runtime_wire::github_repository_scope::{
    GithubRepositoryScope as ModuleScope, GithubRepositoryScopeNeed,
};
use cma_runtime_wire::GithubRepositoryScope;
use GithubRepositoryScopeNeed::{PublicRepo, Repo};

#[test]
fn repository_management_route_validates_its_complete_shape() {
    use cma_runtime_wire::GithubCredentialRoute;

    let mut route = GithubCredentialRoute {
        service_id: "service-3".into(),
        catalog_id: "catalog-4".into(),
        other_services: vec![],
        repository_scope: Some(GithubRepositoryScope {
            repository: "owner/repo".into(),
            required_scope: PublicRepo,
            manage_url: "https://example.invalid/keys/service-3".into(),
        }),
    };
    assert!(route.is_valid());
    for (repository, accepted) in [
        ("org_A/project.v1".to_owned(), true),
        (format!("{}/{}", "a".repeat(100), "Z".repeat(100)), true),
        (format!("a/{}", "Z".repeat(101)), false),
        ("/repo".into(), false),
        ("org/".into(), false),
        ("org/./repo".into(), false),
        ("org/..".into(), false),
        ("./repo".into(), false),
        ("org/répo".into(), false),
    ] {
        route.repository_scope.as_mut().unwrap().repository = repository;
        assert_eq!(route.is_valid(), accepted);
    }
    route.repository_scope.as_mut().unwrap().repository = "owner/repo".into();
    for (url, accepted) in [
        ("https://example.invalid/keys/service-3", true),
        ("https://example.invalid:8484/keys/service-3", true),
        ("http://example.invalid/keys/service-3", false),
        ("https://name@example.invalid/keys/service-3", false),
        ("https://name:pass@example.invalid/keys/service-3", false),
        ("https://example.invalid/keys/service-3?", false),
        ("https://example.invalid/keys/service-3#", false),
        ("https://example.invalid/keys/service-3/", false),
        ("https://example.invalid/keys/catalog-4", false),
        ("invalid", false),
    ] {
        route.repository_scope.as_mut().unwrap().manage_url = url.into();
        assert_eq!(route.is_valid(), accepted, "{url}");
    }
}

#[test]
fn credential_routes_enforce_literals_and_bounds() {
    use cma_runtime_wire::runtime::{GithubCredentialRoute, PlatformServiceRoute};

    let default = GithubCredentialRoute {
        service_id: "github-17".into(),
        catalog_id: "cat_4".into(),
        other_services: vec![],
        repository_scope: None,
    };
    for (id, expected) in [
        (String::new(), false),
        ("A-5_".into(), true),
        ("A.5".into(), false),
        ("é".into(), false),
        ("a".repeat(128), true),
        ("a".repeat(129), false),
    ] {
        let route = GithubCredentialRoute {
            service_id: id,
            ..default.clone()
        };
        assert_eq!(route.is_valid(), expected);
    }
    for (service, slug, catalog, expected) in [
        ("mail-1", "mail", None, true),
        ("mail-1", "mail", Some("mail-cat"), true),
        ("github-17", "mail", None, false),
        ("mail-1", "api-github", None, false),
        ("mail-1", "mail", Some("cat_4"), false),
        ("mail-1", "mail", Some(""), false),
        ("mail.1", "mail", None, false),
        ("mail-1", "mail.0", None, false),
    ] {
        let route = GithubCredentialRoute {
            other_services: vec![PlatformServiceRoute {
                service_id: service.into(),
                slug: slug.into(),
                catalog_id: catalog.map(str::to_owned),
            }],
            ..default.clone()
        };
        assert_eq!(route.is_valid(), expected);
    }
    let mut last = default;
    last.other_services = vec![
        PlatformServiceRoute {
            service_id: "mail-1".into(),
            slug: "mail".into(),
            catalog_id: None
        };
        32
    ];
    assert!(last.is_valid());
    last.other_services.push(last.other_services[0].clone());
    assert!(!last.is_valid());
}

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

#[test]
fn credential_route_wire_bytes_are_stable() {
    use cma_runtime_wire::runtime::{GithubCredentialRoute, PlatformServiceRoute};

    let minimal = GithubCredentialRoute {
        service_id: "git-1".into(),
        catalog_id: "cat-1".into(),
        other_services: vec![],
        repository_scope: None,
    };
    let full = GithubCredentialRoute {
        other_services: vec![PlatformServiceRoute {
            service_id: "mail-1".into(),
            slug: "mail".into(),
            catalog_id: Some("mail-cat".into()),
        }],
        repository_scope: Some(GithubRepositoryScope {
            repository: "owner/repo".into(),
            required_scope: Repo,
            manage_url: "https://example.invalid/keys/git-1".into(),
        }),
        ..minimal.clone()
    };
    for (route, bytes) in [
        (minimal, r#"{"service_id":"git-1","catalog_id":"cat-1"}"#),
        (
            full,
            concat!(
                r#"{"service_id":"git-1","catalog_id":"cat-1","other_services":["#,
                r#"{"service_id":"mail-1","slug":"mail","catalog_id":"mail-cat"}],"#,
                r#""repository_scope":{"repository":"owner/repo","required_scope":"repo","#,
                r#""manage_url":"https://example.invalid/keys/git-1"}}"#,
            ),
        ),
    ] {
        assert!(route.is_valid());
        assert_eq!(serde_json::to_vec(&route).unwrap(), bytes.as_bytes());
        assert_eq!(
            serde_json::from_str::<GithubCredentialRoute>(bytes).unwrap(),
            route
        );
    }
}
