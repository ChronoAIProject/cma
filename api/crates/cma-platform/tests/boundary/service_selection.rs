use std::collections::BTreeSet;

use cma_platform::profiles::service_selection::{
    credential_service, inline_services, ServiceRefusal, ServiceSource,
};
use cma_platform::profiles::{AgentProvider, ModelAccess, SandboxProfileContent};
use cma_types::ServiceId;

#[test]
fn credential_grants_match_the_profile_and_baseline() {
    let provider = AgentProvider::Codex.connection_services();
    let ids = [
        provider.managed,
        provider.legacy_managed,
        provider.subscription,
        "z",
        "a",
        "z",
    ];
    let subset = |mask: usize| {
        ids.iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, id)| ServiceId::new(*id))
            .collect::<Vec<_>>()
    };
    for access in [ModelAccess::ChronoaiManaged, ModelAccess::OwnCredentials] {
        for source in [
            ServiceSource::Selected,
            ServiceSource::Baseline,
            ServiceSource::Provider,
        ] {
            for id in ids {
                let grant = credential_service(
                    id,
                    source,
                    access == ModelAccess::ChronoaiManaged,
                    provider.managed,
                    provider.legacy_managed,
                    provider.subscription,
                );
                let expected = (id == "chrono-llm-public"
                    && access == ModelAccess::ChronoaiManaged)
                    || (matches!(id, "a" | "z") && source != ServiceSource::Provider);
                assert_eq!(grant, expected, "{access:?} {source:?} {id}");
            }
        }
        for selected in 0..1 << ids.len() {
            let profile = SandboxProfileContent {
                cpu_millis: 1000,
                memory_mib: 2048,
                runtime_image: None,
                service_scopes: subset(selected),
                agent_provider: AgentProvider::Codex,
                model_access: access,
                max_workspaces: 1,
                max_agents_per_workspace: 1,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            };
            for required in 0..1 << ids.len() {
                let baseline = subset(required);
                let mut prior: BTreeSet<_> = profile
                    .service_scopes()
                    .iter()
                    .chain(&baseline)
                    .filter(|id| !provider.contains(id.as_str()))
                    .cloned()
                    .collect();
                if access == ModelAccess::ChronoaiManaged {
                    prior.insert(ServiceId::new(provider.managed));
                }
                assert_eq!(
                    profile.credential_services(&baseline),
                    Vec::from_iter(prior),
                    "{access:?} selected={selected} baseline={required}"
                );
            }
        }
    }
}

fn prior_inline<'a>(
    requested: &'a [String],
    baseline: &[&'a str],
    legacy: bool,
) -> Result<Vec<&'a str>, ServiceRefusal> {
    if requested.len() > 64 {
        return Err(ServiceRefusal::TooMany);
    }
    let mut result = if legacy { vec![] } else { baseline.to_vec() };
    for name in requested {
        if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(ServiceRefusal::InvalidName);
        }
        if legacy || !result.contains(&name.as_str()) {
            result.push(name.as_str());
        }
    }
    Ok(result)
}

#[test]
fn inline_scopes_preserve_limits_errors_and_first_occurrences() {
    let ids = [
        "x", "X", "z", " x ", "", "\u{2003}", "a\n", "b\u{7f}", "\u{9f}c",
    ];
    for legacy in [false, true] {
        for baseline in [&[][..], &["z", "x"], &["x", "x"]] {
            for len in 0..=4 {
                for mut index in 0..ids.len().pow(len) {
                    let names: Vec<_> = (0..len)
                        .map(|_| {
                            let name = ids[index % ids.len()];
                            index /= ids.len();
                            name.to_owned()
                        })
                        .collect();
                    assert_eq!(
                        inline_services(&names, baseline, legacy),
                        prior_inline(&names, baseline, legacy),
                        "{legacy} {baseline:?} {names:?}"
                    );
                }
            }
        }
        let max = vec!["é".repeat(128); 64];
        let services = inline_services(&max, &["base"], legacy).unwrap();
        assert_eq!(services.len(), if legacy { 64 } else { 2 });
        assert_eq!(services.last().copied(), Some(max[0].as_str()));
        let mut excess = vec!["x".to_owned(); 65];
        assert_eq!(
            inline_services(&excess, &[], legacy),
            Err(ServiceRefusal::TooMany)
        );
        excess[0].clear();
        assert_eq!(
            inline_services(&excess, &[], legacy),
            Err(ServiceRefusal::TooMany)
        );
        for name in ["x".repeat(257), format!("{}a", "é".repeat(128))] {
            assert_eq!(
                inline_services(&[name], &[], legacy),
                Err(ServiceRefusal::InvalidName)
            );
        }
    }
    let repeated = ["z", "b", "b", " a ", "a"].map(str::to_owned);
    assert_eq!(
        inline_services(&repeated, &["z", "x"], false),
        Ok(vec!["z", "x", "b", " a ", "a"])
    );
    assert_eq!(
        inline_services(&repeated, &["z", "x"], true),
        Ok(vec!["z", "b", "b", " a ", "a"])
    );
}
