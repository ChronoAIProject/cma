use super::*;

#[test]
fn verifies_existing_identity_contract_and_returns_bounded_evidence() {
    let at = now();
    let identity = verify_locally(&Signer::primary().token(&claims(at), "key-1"), at).unwrap();
    assert_eq!(identity.subject, "owner");
    assert_eq!(identity.service_id, "cma-service");
    assert_eq!(identity.jti, "assertion-1");
    assert_eq!(identity.permissions, ["cma:sandbox:use", "cma:agent:write"]);
    assert_eq!(identity.profile.display_name.as_deref(), Some("Owner"));
    assert_eq!(
        identity.profile.email.as_deref(),
        Some("owner@example.test")
    );
    assert_eq!(
        identity
            .expires_at
            .duration_since(UNIX_EPOCH + Duration::from_secs(at as u64))
            .unwrap(),
        Duration::from_secs(60)
    );
}

#[test]
fn destination_identity_and_permissions_are_required_and_strictly_typed() {
    let at = now();
    for (field, replacement) in [
        ("iss", json!("https://wrong.example")),
        ("aud", json!("other-service")),
        ("aud", json!(["https://cma.example/agent-manager"])),
        ("nyx_service_id", json!("other-service")),
        ("sub", json!("")),
        ("sub", json!("owner\n")),
        ("jti", json!("")),
        ("permissions", json!("cma:*")),
        ("permissions", json!([null])),
        ("permissions", json!(["cma:sandbox:use\n"])),
    ] {
        let mut value = claims(at);
        value[field] = replacement;
        assert!(
            matches!(
                verify_locally(&Signer::primary().token(&value, "key-1"), at),
                Err(VerifyError::Rejected(_))
            ),
            "{field}"
        );
    }
    for field in [
        "sub",
        "iss",
        "aud",
        "nyx_service_id",
        "iat",
        "exp",
        "jti",
        "permissions",
    ] {
        let mut value = claims(at);
        value.as_object_mut().unwrap().remove(field);
        assert!(
            verify_locally(&Signer::primary().token(&value, "key-1"), at).is_err(),
            "missing {field}"
        );
    }
    let mut no_permissions = claims(at);
    no_permissions["permissions"] = json!([]);
    assert!(
        verify_locally(&Signer::primary().token(&no_permissions, "key-1"), at)
            .unwrap()
            .permissions
            .is_empty()
    );
}

#[test]
fn expiry_future_issue_time_not_before_and_maximum_lifetime_are_enforced() {
    let at = now();
    for (iat, exp, nbf) in [
        (at - 60, at, None),
        (at - 61, at - 1, None),
        (at, at + 61, None),
        (at, at, None),
        (at + 6, at + 66, None),
        (-1, at + 60, None),
        (at, at + 60, Some(at + 6)),
        (at, at + 60, Some(at + 60)),
        (at, at + 60, Some(-1)),
    ] {
        let mut value = claims(at);
        value["iat"] = json!(iat);
        value["exp"] = json!(exp);
        if let Some(nbf) = nbf {
            value["nbf"] = json!(nbf);
        }
        assert_eq!(
            verify_locally(&Signer::primary().token(&value, "key-1"), at).unwrap_err(),
            VerifyError::Rejected("token_time")
        );
    }
    let mut value = claims(at + 5);
    value["nbf"] = json!(at + 5);
    assert!(verify_locally(&Signer::primary().token(&value, "key-1"), at).is_ok());
}

#[test]
fn algorithm_type_header_key_source_and_duplicate_header_fields_are_rejected() {
    let at = now();
    for header in [
        json!({"alg":"none","typ":"JWT","kid":"key-1"}),
        json!({"alg":"HS256","typ":"JWT","kid":"key-1"}),
        json!({"alg":"RS256","typ":"at+jwt","kid":"key-1"}),
        json!({"alg":"RS256","typ":"JWT"}),
        json!({"alg":"RS256","typ":"JWT","kid":""}),
        json!({"alg":"RS256","typ":"JWT","kid":"key-1","jku":"https://attacker.example/jwks"}),
        json!({"alg":"RS256","typ":"JWT","kid":"key-1","b64":false}),
        json!({"alg":"RS256","typ":"JWT","kid":"key-1","crit":["custom"]}),
    ] {
        let raw = Signer::primary().raw(&header.to_string(), &claims(at).to_string());
        assert_eq!(
            verify_locally(&raw, at).unwrap_err(),
            VerifyError::Rejected("token_header")
        );
    }
    let duplicated = r#"{"alg":"RS256","alg":"RS256","typ":"JWT","kid":"key-1"}"#;
    assert!(Token::parse(&Signer::primary().raw(duplicated, &claims(at).to_string())).is_err());
}

#[test]
fn duplicate_claims_and_other_nyxid_token_families_do_not_authenticate() {
    let at = now();
    let duplicate = format!("{{\"sub\":\"other-owner\",{}", &claims(at).to_string()[1..]);
    let header = json!({"alg":"RS256","typ":"JWT","kid":"key-1"}).to_string();
    assert_eq!(
        verify_locally(&Signer::primary().raw(&header, &duplicate), at).unwrap_err(),
        VerifyError::Rejected("token_claims")
    );
    for (key, value) in [
        ("token_type", json!("access")),
        ("scope", json!("proxy")),
        ("act", json!({"sub":"cma"})),
        ("resource_request", json!({"method":"GET"})),
    ] {
        let mut other = claims(at);
        other[key] = value;
        assert_eq!(
            verify_locally(&Signer::primary().token(&other, "key-1"), at).unwrap_err(),
            VerifyError::Rejected("token_claims")
        );
    }
}

#[test]
fn jwks_rejects_duplicate_ids_fields_and_invalid_key_purpose() {
    let key = Signer::primary().key("key-1");
    assert!(KeySet::parse(
        json!({"keys":[key.clone(),key.clone()]})
            .to_string()
            .as_bytes()
    )
    .is_err());
    let duplicate_kid = format!(
        "{{\"keys\":[{{\"kid\":\"key-1\",{}]}}",
        &key.to_string()[1..]
    );
    assert!(KeySet::parse(duplicate_kid.as_bytes()).is_err());
    for (field, value) in [
        ("kty", json!("EC")),
        ("alg", json!("HS256")),
        ("use", json!("enc")),
        ("key_ops", json!(["sign"])),
        ("key_ops", json!(["verify", "sign"])),
        ("n", json!("AA")),
        ("e", json!("AA")),
    ] {
        let mut key = key.clone();
        key[field] = value;
        assert!(
            KeySet::parse(json!({"keys":[key]}).to_string().as_bytes()).is_err(),
            "{field}"
        );
    }
    assert!(KeySet::parse(json!({"keys":[]}).to_string().as_bytes()).is_err());
    assert!(KeySet::parse(&vec![b' '; MAX_JWKS_BYTES + 1]).is_err());
}

#[test]
fn endpoint_configuration_and_http_header_multiplicity_are_validated() {
    for url in [
        "http://nyx.example/jwks",
        "https://user:pass@nyx.example/jwks",
        "https://nyx.example/jwks?query=1",
        "https://nyx.example/jwks#fragment",
        "file:///tmp/jwks",
    ] {
        assert!(Verifier::new(config(url.into())).is_err(), "{url}");
    }
    assert!(Verifier::new(config("http://127.0.0.1:10000/jwks".into())).is_ok());
    let mut headers = axum::http::HeaderMap::new();
    assert!(identity_token(&headers).unwrap().is_none());
    headers.append(HEADER, "token-one".parse().unwrap());
    assert_eq!(identity_token(&headers).unwrap(), Some("token-one"));
    headers.append(HEADER, "token-two".parse().unwrap());
    assert_eq!(
        identity_token(&headers).unwrap_err(),
        VerifyError::Rejected("duplicate_identity_header")
    );
}
