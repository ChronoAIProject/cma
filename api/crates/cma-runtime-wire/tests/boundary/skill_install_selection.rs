use cma_runtime_wire::agent_skill_install::{AgentSkillUpgrade, AgentSkillUpgradeRefusal};
use cma_runtime_wire::{AgentSkill, AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSlot};

#[test]
fn skill_upgrade_refusals_keep_exact_const_codes_and_errors() {
    use AgentSkillUpgradeRefusal::*;

    const CODES: [&str; 5] = [
        Modified.code(),
        PreviousUnavailable.code(),
        RetentionFull.code(),
        RecoveryConflict.code(),
        PreparationExhausted.code(),
    ];
    let cases = [
        (
            Modified,
            "agent_skill_upgrade_modified",
            "Save edits outside the skill directory and restore the installed archive's files before retrying.",
        ),
        (
            PreviousUnavailable,
            "agent_skill_upgrade_previous_unavailable",
            "Restore access to the exact previous archive or its checksum-verified warm cache before retrying.",
        ),
        (
            RetentionFull,
            "agent_skill_upgrade_retention_full",
            "Ask an infrastructure operator to archive settled retained skill trees; CMA has no retention cleanup endpoint. Preserve pending evidence, then retry.",
        ),
        (
            RecoveryConflict,
            "agent_skill_upgrade_recovery_conflict",
            "The previous version remains effective. Preserve the staged trees; save and restore local skill edits, then retry with a new key.",
        ),
        (
            PreparationExhausted,
            "agent_skill_upgrade_preparation_exhausted",
            "The previous version remains effective. Preparation failed five times; restore the archive or runtime dependency, then retry with a new key.",
        ),
    ];
    for ((refusal, code, message), const_code) in cases.into_iter().zip(CODES) {
        assert_eq!(const_code, code);
        assert_eq!(refusal.code(), code);
        assert_eq!(refusal.to_string(), message);
        assert!(std::error::Error::source(&refusal).is_none());
    }
}

fn skill(version: &str, digest_byte: char) -> AgentSkill {
    AgentSkill {
        id: "fixture-skill".into(),
        name: Some("Fixture skill".into()),
        version: Some(version.into()),
        archive_sha256: digest_byte.to_string().repeat(64),
        source_url: "https://example.invalid/fixture".into(),
    }
}

#[test]
fn skill_install_retains_identity_and_validates_exact_receipt_fields() {
    let slot = AgentSlot::new("fixture-agent");
    let previous = skill("1", 'a');
    let current = skill("2", 'b');
    let mut install = AgentSkillInstallRequest::new(slot.clone(), previous.clone());
    assert_eq!(
        install.request_sha256,
        "10334726e54c9bd58faedfb29625e930dd3e31cb9b51177f8e3e88dc004b562e"
    );
    let receipt = AgentSkillInstallReceipt::from_request(&install);
    assert!(receipt.matches(&install));
    assert_eq!(receipt.agent_id.as_str(), "fixture-agent");
    assert_eq!(receipt.skill_id, "fixture-skill");
    assert_eq!(receipt.operation_id, install.operation_id);
    assert_eq!(receipt.request_sha256, install.request_sha256);
    assert_eq!(receipt.archive_sha256, "a".repeat(64));
    for literal in [
        r#"{"operation_id":"op","request_sha256":"digest","agent_id":"a","skill":{"id":"s","archive_sha256":"archive","source_url":"https://example.invalid/archive"}}"#,
        r#"{"operation_id":"op","request_sha256":"digest","agent_id":"a","skill":{"id":"s","archive_sha256":"archive","source_url":"https://example.invalid/archive"},"upgrade":{"sequence":7,"previous":{"id":"s","archive_sha256":"archive","source_url":"https://example.invalid/archive"},"previous_receipt":null}}"#,
    ] {
        let request: AgentSkillInstallRequest = serde_json::from_str(literal).unwrap();
        assert_eq!(serde_json::to_string(&request).unwrap(), literal);
    }
    install.skill.source_url = "https://example.invalid/alternate".into();
    assert!(install.has_valid_sha256());
    install.skill.version = Some("2".into());
    assert!(!install.has_valid_sha256());
    let receipt_bytes = r#"{"operation_id":"op","request_sha256":"digest","agent_id":"a","skill_id":"s","archive_sha256":"archive"}"#;
    let decoded: AgentSkillInstallReceipt = serde_json::from_str(receipt_bytes).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), receipt_bytes);
    let mut upgrade = AgentSkillInstallRequest::upgrade(slot, current, previous, None, 7);
    assert_eq!(
        upgrade.operation_id,
        "agent:fixture-agent:skill:fixture-skill:upgrade:7:v1"
    );
    assert_eq!(
        upgrade.request_sha256,
        "6cde1ce887cd792f462f888f71006790c073713d3d5c386512d0a02f72675a9c"
    );
    let retained = AgentSkillInstallReceipt::from_request(&upgrade);
    assert!(retained.matches(&upgrade));
    upgrade.skill.archive_sha256 = "c".repeat(64);
    assert!(!retained.matches(&upgrade));
    assert!(!upgrade.has_valid_sha256());
}

#[test]
fn skill_request_sequence_selects_only_the_present_upgrade() {
    let agent = AgentSlot::new("fixture-agent");
    let previous = skill("1", 'a');
    let current = skill("2", 'b');
    let install = AgentSkillInstallRequest::new(agent.clone(), previous.clone());
    assert!(install.upgrade.is_none());
    assert_eq!(install.sequence(), 0);
    assert_eq!(
        install.operation_id,
        "agent:fixture-agent:skill:fixture-skill:install:v1"
    );

    let mut encoded = serde_json::to_value(&install).unwrap();
    assert!(encoded.get("upgrade").is_none());
    let decoded: AgentSkillInstallRequest = serde_json::from_value(encoded.clone()).unwrap();
    assert!(decoded.upgrade.is_none());
    assert_eq!(decoded.sequence(), 0);
    encoded["upgrade"] = serde_json::Value::Null;
    let decoded: AgentSkillInstallRequest = serde_json::from_value(encoded).unwrap();
    assert!(decoded.upgrade.is_none());
    assert_eq!(decoded.sequence(), 0);

    let previous_receipt = AgentSkillInstallReceipt::from_request(&install);
    for sequence in [0, 1, 7, u64::MAX - 1, u64::MAX] {
        for receipt in [None, Some(previous_receipt.clone())] {
            let request = AgentSkillInstallRequest::upgrade(
                agent.clone(),
                current.clone(),
                previous.clone(),
                receipt.clone(),
                sequence,
            );
            assert!(request.upgrade.is_some());
            assert_eq!(request.sequence(), sequence);
            let material = request.upgrade.as_ref().unwrap();
            assert_eq!(request.agent_id, agent);
            assert_eq!(request.skill, current);
            assert_eq!(material.previous, previous);
            assert_eq!(material.previous_receipt, receipt);
            if sequence == 0 {
                assert_eq!(
                    request.operation_id,
                    "agent:fixture-agent:skill:fixture-skill:upgrade:0:v1"
                );
            }
            let decoded: cma_runtime_wire::agent_skill_install::AgentSkillInstallRequest =
                serde_json::from_value(serde_json::to_value(&request).unwrap()).unwrap();
            assert!(decoded.upgrade.is_some());
            assert_eq!(decoded.sequence(), sequence);
        }
    }

    // The selector reads the variant even when the request identity is stale.
    let mut request = install;
    request.upgrade = Some(Box::new(AgentSkillUpgrade {
        sequence: 37,
        previous,
        previous_receipt: Some(previous_receipt),
    }));
    assert_eq!(request.sequence(), 37);
    request.upgrade.as_mut().unwrap().sequence = u64::MAX;
    assert_eq!(request.sequence(), u64::MAX);
    request.upgrade = None;
    assert_eq!(request.sequence(), 0);
}
