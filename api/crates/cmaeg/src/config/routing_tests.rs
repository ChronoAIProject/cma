use super::*;
use serde_json::json;

#[test]
fn accepted_answer_receipts_default_off_and_require_routed_recovery() {
    let mut config = RoutingConfig::default();
    assert!(!config.accepted_answer_receipts_enabled);
    config.accepted_answer_receipts_enabled = true;
    assert!(config.validate().is_err());
    config.recovery_enabled = true;
    assert!(config.validate().is_ok());
}

#[test]
fn legacy_recovery_pacing_is_opt_in_and_requires_recovery() {
    let mut config = RoutingConfig::default();
    assert!(!config.legacy_recovery_pacing_enabled);
    config.legacy_recovery_pacing_enabled = true;
    assert!(config.validate().is_err());
    config.recovery_enabled = true;
    assert!(config.validate().is_ok());
}

#[test]
fn provider_start_measurement_requires_the_durable_reader() {
    let config = RoutingConfig::default();
    assert!(!config.provider_start_measurement_enabled);
    let mut enabled = RoutingConfig {
        provider_start_measurement_enabled: true,
        ..config
    };
    assert!(enabled.validate().is_err());
    enabled.recovery_enabled = true;
    assert!(enabled.validate().is_ok());
}

#[test]
fn self_service_custom_writer_requires_durable_reader() {
    let mut config = RoutingConfig::default();
    assert!(!config.custom_durable_execution_enabled);
    config.custom_durable_execution_enabled = true;
    assert!(config.validate().is_err());
    config.recovery_enabled = true;
    assert!(config.validate().is_ok());
    config.custom_durable_execution_enabled = false;
    assert!(config.validate().is_ok());
}

#[test]
fn replacement_selection_is_explicit_and_can_stop_without_disabling_generation_readers() {
    let mut config = RoutingConfig::default();
    assert!(!config.binding_preparation_enabled);
    assert!(config.binding_replacement_bindings.is_empty());
    assert!(binding_replacements(None).unwrap().is_empty());
    assert!(binding_replacements(Some("*")).is_err());
    assert!(binding_replacements(Some("binding/path")).is_err());
    assert_eq!(
        binding_replacements(Some(" binding_one,binding_one ")).unwrap(),
        BTreeSet::from(["binding_one".into()])
    );
    config
        .binding_replacement_bindings
        .insert("binding_one".into());
    assert!(config.validate().is_err());
    config.recovery_enabled = true;
    config.binding_preparation_enabled = true;
    assert!(config.validate().is_ok());
    config.binding_replacement_bindings.clear();
    assert!(config.validate().is_ok());
}

#[test]
fn admission_requires_recovery_but_recovery_can_continue_after_admission_stops() {
    let mut config = RoutingConfig::default();
    assert!(!config.quoted_context_enabled);
    config.quoted_context_enabled = true;
    assert!(config.validate().is_err());
    config.quoted_context_enabled = false;
    assert!(config.validate().is_ok());
    config.admission_enabled = true;
    assert!(config.validate().is_err());
    config.admission_enabled = false;
    config.execution_records.insert("retained-channel".into());
    assert!(config.validate().is_err());
    config.recovery_enabled = true;
    assert!(config.validate().is_ok());
    config.admission_enabled = true;
    assert!(config.validate().is_ok());
}

#[test]
fn execution_selection_defaults_off_and_rejects_broad_or_invalid_selection() {
    assert!(execution_records(None).unwrap().is_empty());
    assert!(execution_records(Some(" , ")).unwrap().is_empty());
    let record = "11111111-1111-4111-8111-111111111111";
    assert_eq!(
        execution_records(Some(&format!(" {record},{record} "))).unwrap(),
        BTreeSet::from([record.to_owned()])
    );
    assert!(execution_records(Some("*")).is_err());
    assert!(execution_records(Some("invalid/record")).is_err());
    let records = (0..65)
        .map(|n| format!("11111111-1111-4111-8111-{n:012}"))
        .collect::<Vec<_>>();
    assert!(execution_records(Some(&records.join(","))).is_err());
    assert_eq!(
        execution_records(Some(&records[..64].join(",")))
            .unwrap()
            .len(),
        64
    );
}

fn registry(slugs: &[&str]) -> ProviderRegistry {
    let entries: Vec<_> = slugs
        .iter()
        .map(|slug| {
            json!({
                "slug": slug,
                "base_url": "http://127.0.0.1:8080",
                "kind": "responses_http",
                "paths": {
                    "agent_card": "/.well-known/agent-card.json",
                    "binding": "/bindings/{binding_id}",
                    "conversation": "/bindings/{binding_id}/conversations/{conversation_id}",
                    "responses": "/responses"
                },
                "max_inflight": 1
            })
        })
        .collect();
    ProviderRegistry::parse(&serde_json::Value::Array(entries).to_string()).unwrap()
}

fn parsed(value: Option<&str>, registry: &ProviderRegistry) -> Vec<String> {
    non_human_providers(value, registry)
        .unwrap()
        .into_iter()
        .collect()
}

fn detail(error: ConfigError) -> String {
    match error {
        ConfigError::Routing(detail) => detail,
        other => panic!("expected an invalid routing configuration, got {other}"),
    }
}

#[test]
fn unset_selects_cma_codex_when_it_is_configured() {
    assert_eq!(
        parsed(None, &registry(&["cma_codex", "nyxbot"])),
        ["cma_codex"]
    );
}

#[test]
fn unset_selects_nothing_without_cma_codex() {
    assert!(parsed(None, &registry(&["nyxbot"])).is_empty());
    assert!(parsed(None, &ProviderRegistry::default()).is_empty());
}

#[test]
fn an_explicit_list_is_trimmed_and_sorted() {
    let configured = registry(&["cma_codex", "nyxbot"]);
    assert_eq!(
        parsed(Some(" nyxbot , cma_codex "), &configured),
        ["cma_codex", "nyxbot"]
    );
    assert_eq!(parsed(Some("nyxbot"), &configured), ["nyxbot"]);
}

#[test]
fn an_empty_value_names_no_provider() {
    let configured = registry(&["cma_codex"]);
    assert!(parsed(Some(""), &configured).is_empty());
    assert!(parsed(Some(" , ,"), &configured).is_empty());
}

#[test]
fn an_unknown_slug_fails_startup_naming_the_key() {
    let configured = registry(&["cma_codex"]);
    let error = non_human_providers(Some("cma_codex,aevatar"), &configured).unwrap_err();
    assert_eq!(
        error.to_string(),
        "routing configuration is invalid: CMAEG_NON_HUMAN_PROVIDERS names unknown provider aevatar"
    );
    // A configured registry is required even for the default slug.
    assert_eq!(
        detail(non_human_providers(Some("cma_codex"), &ProviderRegistry::default()).unwrap_err()),
        "CMAEG_NON_HUMAN_PROVIDERS names unknown provider cma_codex"
    );
    // Not even a slug: it is refused the same way.
    assert_eq!(
        detail(non_human_providers(Some("Not A Slug"), &configured).unwrap_err()),
        "CMAEG_NON_HUMAN_PROVIDERS names unknown provider Not A Slug"
    );
}

#[test]
fn duplicates_collapse() {
    assert_eq!(
        parsed(Some("cma_codex,cma_codex"), &registry(&["cma_codex"])),
        ["cma_codex"]
    );
}

#[test]
fn at_most_eight_distinct_providers_are_accepted() {
    let names: Vec<String> = (0..9).map(|index| format!("provider_{index}")).collect();
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    let configured = registry(&all);
    assert_eq!(
        detail(non_human_providers(Some(&all.join(",")), &configured).unwrap_err()),
        "CMAEG_NON_HUMAN_PROVIDERS names more than 8 providers"
    );
    let mut eight_with_repeat = all[..8].to_vec();
    eight_with_repeat.push(all[0]);
    assert_eq!(
        parsed(Some(&eight_with_repeat.join(",")), &configured).len(),
        8
    );
}
