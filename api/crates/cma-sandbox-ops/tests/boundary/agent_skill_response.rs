use cma_sandbox_ops::agent_skills::{response::{decode_ornn_material, validate_ornn_release}, AgentSkillResolutionError};

fn refusal(detail: &str) -> AgentSkillResolutionError {
    AgentSkillResolutionError::Invalid(format!("skill reference 4: {detail}"))
}

#[test]
fn reports_the_envelope_error_before_missing_or_supplied_material() {
    for body in [
        br#"{"error":"explicit","data":null}"#.as_slice(),
        br#"{"error":"explicit","data":{"guid":"id","name":"name","version":"2.1","skillHash":"archive"}}"#.as_slice(),
    ] {
        assert_eq!(
            decode_ornn_material(body, false, "id", 4).unwrap_err(),
            refusal("Ornn success response contains an error"),
        );
    }
    assert_eq!(
        decode_ornn_material(br#"{"error":null}"#, false, "id", 4).unwrap_err(),
        refusal("Ornn success response has no data"),
    );
    assert_eq!(
        decode_ornn_material(b"{invalid", false, "id", 4).unwrap_err(),
        refusal("Ornn response is not valid JSON"),
    );
    let material = decode_ornn_material(
        br#"{"data":{"guid":"id","name":"label","version":"2.1","skillHash":"archive"}}"#,
        false,
        "id",
        4,
    )
    .unwrap();
    assert_eq!(
        (
            material.guid.as_str(),
            material.name.as_str(),
            material.version.as_str(),
            material.skill_hash.as_str()
        ),
        ("id", "label", "2.1", "archive"),
    );
}

#[test]
fn shared_material_requires_the_exact_explicitly_public_skill() {
    let payload = |guid, private| {
        serde_json::to_vec(&serde_json::json!({
            "data": {"guid": guid, "name":"label","version":"2.1","skillHash":"archive","isPrivate":private}
        })).unwrap()
    };
    for private in [None, Some(true)] {
        assert_eq!(
            decode_ornn_material(&payload("foreign", private), true, "id", 4).unwrap_err(),
            refusal("only explicitly public skills may be prepared for shared warm environments"),
        );
    }
    assert_eq!(
        decode_ornn_material(&payload("foreign", Some(false)), true, "id", 4).unwrap_err(),
        refusal("Ornn response changed the skill identity"),
    );
    assert_eq!(
        decode_ornn_material(&payload("id", Some(false)), true, "id", 4)
            .unwrap()
            .guid,
        "id",
    );
    assert!(decode_ornn_material(&payload("id", Some(true)), false, "id", 4).is_ok());
}

#[test]
fn only_a_literal_release_pins_the_provider_version() {
    for requested in [None, Some("@stable"), Some("2.1")] {
        assert_eq!(validate_ornn_release(requested, "2.1", 4), Ok(()));
    }
    for (requested, observed) in [
        (Some("2.1"), "2.2"),
        (None, "01.2"),
        (None, "1.2.3"),
        (None, "1234567890123456789.1"),
    ] {
        assert_eq!(
            validate_ornn_release(requested, observed, 4),
            Err(refusal("Ornn response changed the pinned version")),
        );
    }
    assert_eq!(validate_ornn_release(None, "123456789012345678.1", 4), Ok(()));
}
