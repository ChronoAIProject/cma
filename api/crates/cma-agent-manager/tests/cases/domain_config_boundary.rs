use cma_agent_manager::config::{
    agent_manager::AgentManagerReplicas, execution, legal_terms, task_experience,
};
use layer2_core::{
    sandbox::{
        task_experience::TaskExperienceCapability::TaskHomeAdmission, ProvisioningExecution,
    },
    SubjectId,
};

#[test]
fn replicas_preserve_lookup_order_and_relay_bounds() {
    const ENABLED: &str = "CHRONO_AGENT_MANAGER_REPLICAS_ENABLED";
    const RELAY: &str = "CHRONO_AGENT_MANAGER_RELAY_ADDRESS";
    const LIMIT: &str = "CHRONO_AGENT_MANAGER_MAX_OWNED_AGENTS";
    for enabled in [None, Some("false")] {
        let mut visited = Vec::new();
        let result = AgentManagerReplicas::from_lookup(&mut |key| {
            visited.push(key.to_owned());
            Ok(enabled.map(str::to_owned))
        });
        assert_eq!(result.unwrap(), None);
        assert_eq!(visited, [ENABLED]);
    }
    let mut visited = Vec::new();
    let accepted = AgentManagerReplicas::from_lookup(&mut |key| {
        visited.push(key.to_owned());
        Ok(match key {
            ENABLED => Some("true".into()),
            RELAY => Some("https://relay.example.test".into()),
            LIMIT => Some("1".into()),
            _ => None,
        })
    })
    .unwrap()
    .unwrap();
    assert_eq!(accepted.relay_address, "https://relay.example.test/");
    assert_eq!(accepted.max_owned_agents, 1);
    assert_eq!(visited[..3], [ENABLED, RELAY, LIMIT]);
    for address in [
        "https://user@relay.example.test/".to_owned(),
        "https://relay.example.test/path".to_owned(),
        format!("https://relay.example.test/{}", " ".repeat(2_049)),
    ] {
        let error = AgentManagerReplicas::from_lookup(&mut |key| {
            Ok(match key {
                ENABLED => Some("true".into()),
                RELAY => Some(address.clone()),
                unexpected => panic!("unexpected setting {unexpected}"),
            })
        })
        .unwrap_err();
        assert!(error.contains("bounded HTTP origin"));
    }
}

#[test]
fn execution_keeps_defaults_and_the_command_minimum() {
    assert_eq!(
        execution::from_lookup(&mut |_| Ok(None)).unwrap(),
        ProvisioningExecution::default()
    );
    let error = execution::from_lookup(&mut |key| {
        Ok(Some(
            match key {
                "CHRONO_INSTALL_COMMAND_TIMEOUT_SECONDS" => "60",
                "CHRONO_INSTALL_TOTAL_TIMEOUT_SECONDS" => "59",
                unexpected => panic!("unexpected setting {unexpected}"),
            }
            .into(),
        ))
    })
    .unwrap_err();
    assert!(error.contains("CHRONO_INSTALL_TOTAL_TIMEOUT_SECONDS"));
}

#[test]
fn legal_terms_keep_field_order_and_error_precedence() {
    let terms = |value: &str| legal_terms::from_lookup(&mut |_| Ok(Some(value.into())));
    assert!(terms("").unwrap().is_none());
    let valid = terms("1 https://legal.example.test/terms https://legal.example.test/privacy")
        .unwrap()
        .unwrap();
    assert_eq!(valid.version(), "1");
    assert_eq!(valid.terms_url(), "https://legal.example.test/terms");
    assert_eq!(valid.privacy_url(), "https://legal.example.test/privacy");
    for malformed in ["1", "1 first", "1  first second", "1 first second "] {
        assert!(terms(malformed)
            .unwrap_err()
            .contains("separated by single spaces"));
    }
    for invalid in [
        " first second",
        "é first second",
        "1 https://legal.example.test/terms ",
    ] {
        assert!(terms(invalid)
            .unwrap_err()
            .starts_with("CHRONO_LEGAL_TERMS: "));
    }
}

#[test]
fn task_experience_stays_off_without_an_explicit_policy() {
    let owner = SubjectId::new("owner-a");
    assert!(!task_experience::from_lookup(&mut |_| Ok(None))
        .unwrap()
        .allows(&owner, TaskHomeAdmission));
    let policy = task_experience::from_lookup(&mut |_| {
        Ok(Some(
            r#"{"mode":"accounts","accounts":["owner-a"],"capabilities":["task_home_admission"]}"#
                .into(),
        ))
    })
    .unwrap();
    assert!(policy.allows(&owner, TaskHomeAdmission));
    assert!(!policy.allows(&SubjectId::new("owner-ab"), TaskHomeAdmission));
    assert!(task_experience::from_lookup(&mut |_| Ok(Some(String::new()))).is_err());
}
