use cma_runtime_policy::{Freshness, RuntimeSwitchKey, Scope, SourceMode};
use std::{
    process::Command,
    time::{Duration, Instant},
};

const PROBE: &str = "CMAEG_TEST_RUNTIME_POLICY_ENV";

#[test]
fn environment_policy_preserves_all_gateway_defaults_and_explicit_overrides() {
    use base64::Engine as _;
    let keys = RuntimeSwitchKey::ALL
        .into_iter()
        .filter(|key| key.spec().owner == Scope::EventGateway)
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 3);
    let key = base64::engine::general_purpose::STANDARD_NO_PAD.encode([1; 32]);
    for changed in std::iter::once(None).chain(keys.iter().copied().map(Some)) {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .env_clear()
            .args([
                "runtime_policy::environment_tests::gateway_environment_probe",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(PROBE, changed.map_or("defaults", |key| key.spec().name))
            .env("CMAEG_MASTER_KEYS", format!("1:{key}"))
            .env("CMAEG_PUBLIC_URL", "https://gateway.example.test")
            .env("CMAEG_CMA_BASE_URL", "https://manager.example.test")
            .env("CMAEG_NYXID_BASE_URL", "https://identity.example.test")
            .env("CMAEG_CMA_SERVICE_TOKEN", "fixture");
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            child.env("LLVM_PROFILE_FILE", profile);
        }
        if let Some(key) = changed {
            child.env(key.spec().name, (!key.spec().default).to_string());
        }
        let result = child.output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("checked all three Gateway switches"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
#[ignore = "runs in the configuration probe subprocess"]
fn gateway_environment_probe() {
    let Ok(changed) = std::env::var(PROBE) else {
        return;
    };
    let config = crate::Config::from_env().unwrap();
    let provider = crate::providers::ProviderClient::from_config(&config).unwrap();
    let policy = provider.runtime_policy_for_operation().unwrap();
    assert_eq!(policy.source(), SourceMode::Environment);
    assert_eq!(policy.freshness(), Freshness::Environment);
    for key in RuntimeSwitchKey::ALL
        .into_iter()
        .filter(|key| key.spec().owner == Scope::EventGateway)
    {
        assert_eq!(
            policy.enabled(key),
            Some(key.spec().default ^ (changed == key.spec().name)),
            "{}",
            key.spec().name
        );
    }
    let outbound = changed != RuntimeSwitchKey::OutboundMessages.spec().name;
    assert_eq!(policy.allows_new_outbound(), outbound);
    assert_eq!(policy.source_age(), None);
    let diagnostics = changed == RuntimeSwitchKey::GatewayContextDiagnostics.spec().name;
    let cell = super::environment(&config, diagnostics).unwrap();
    use cma_runtime_policy::RuntimePolicyReader as _;
    assert_eq!(
        cell.for_operation(Instant::now() + Duration::from_secs(120))
            .allows_new_outbound(),
        outbound
    );
    println!("checked all three Gateway switches");
}
