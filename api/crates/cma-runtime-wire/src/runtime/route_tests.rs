use super::*;
use crate::github_repository_scope::GithubRepositoryScopeNeed::Repo;

fn original(route: &GithubCredentialRoute) -> bool {
    route::valid_proxy_selector(&route.service_id)
        && route::valid_proxy_selector(&route.catalog_id)
        && route
            .repository_scope
            .as_ref()
            .is_none_or(|scope| scope.is_valid(&route.service_id))
        && route::other_services_valid(&route.service_id, &route.catalog_id, &route.other_services)
}

#[test]
fn credential_route_acceptance_matches_the_original_expression() {
    let other = PlatformServiceRoute {
        service_id: "mail-1".into(),
        slug: "mail".into(),
        catalog_id: Some("mail-cat".into()),
    };
    let invalid = PlatformServiceRoute {
        slug: "api-github".into(),
        ..other.clone()
    };
    let alternatives = [vec![], vec![other.clone()], vec![invalid], vec![other; 33]];
    let mut cases = 0;
    for service in ["git-1", "bad.service"] {
        for catalog in ["cat-1", "bad.catalog"] {
            for observed in [None, Some(true), Some(false)] {
                let repository_scope = observed.map(|valid| GithubRepositoryScope {
                    repository: "owner/repo".into(),
                    required_scope: Repo,
                    manage_url: format!(
                        "https://example.invalid/keys/{}",
                        if valid { service } else { "different" }
                    ),
                });
                assert_eq!(
                    repository_scope
                        .as_ref()
                        .map(|scope| scope.is_valid(service)),
                    observed
                );
                for others in &alternatives {
                    let route = GithubCredentialRoute {
                        service_id: service.into(),
                        catalog_id: catalog.into(),
                        repository_scope: repository_scope.clone(),
                        other_services: others.clone(),
                    };
                    assert_eq!(route.is_valid(), original(&route), "{route:?}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 48);
}
