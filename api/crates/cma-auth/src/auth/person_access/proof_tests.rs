use super::*;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
use serde_json::Value;

fn verify(header: &HeaderValue) -> (Value, Value) {
    assert!(header.is_sensitive());
    let proof = header.to_str().unwrap();
    assert!(!format!("{header:?}").contains(proof));
    let (input, signature) = proof.rsplit_once('.').unwrap();
    let (protected, claims) = input.split_once('.').unwrap();
    let parse =
        |text: &str| serde_json::from_slice::<Value>(&BASE64.decode(text).unwrap()).unwrap();
    let protected = parse(protected);
    assert_eq!(protected["typ"], "dpop+jwt");
    assert_eq!(protected["alg"], "ES256");
    let jwk = &protected["jwk"];
    assert_eq!(jwk["kty"], "EC");
    assert_eq!(jwk["crv"], "P-256");
    assert_eq!(jwk.as_object().unwrap().len(), 4);
    let mut point = vec![4];
    for field in ["x", "y"] {
        let coordinate = BASE64.decode(jwk[field].as_str().unwrap()).unwrap();
        assert_eq!(coordinate.len(), 32);
        point.extend(coordinate);
    }
    let signature = BASE64.decode(signature).unwrap();
    assert_eq!(signature.len(), 64);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &point)
        .verify(input.as_bytes(), &signature)
        .unwrap();
    (jwk.clone(), parse(claims))
}

#[test]
fn each_attempt_signs_the_method_and_issuer_path_with_a_fresh_identifier() {
    let key = generate_key().unwrap();
    let endpoint =
        Url::parse("https://ISSUER.example.test:8443/oauth/token?q=ignored#ignored").unwrap();
    let now = || {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let before = now();
    let first = sign(&key, &Method::POST, &endpoint).unwrap();
    let (jwk, claims) = verify(&first);
    assert_eq!(claims.as_object().unwrap().len(), 4);
    assert_eq!(claims["htm"], "POST");
    assert_eq!(
        claims["htu"],
        "https://issuer.example.test:8443/oauth/token"
    );
    assert!((before..=now()).contains(&claims["iat"].as_u64().unwrap()));
    assert!(!claims["jti"].as_str().unwrap().is_empty());
    assert!(!first.to_str().unwrap().contains(key.expose()));
    let (retry, next) = verify(&sign(&key, &Method::POST, &endpoint).unwrap());
    assert_eq!(retry, jwk);
    assert_ne!(next["jti"], claims["jti"]);
    let (other, deletion) =
        verify(&sign(&generate_key().unwrap(), &Method::DELETE, &endpoint).unwrap());
    assert_ne!(other, jwk);
    assert_eq!(deletion["htm"], "DELETE");
}

#[test]
fn invalid_proof_key_never_enters_diagnostics() {
    for bad in ["invalid fixture material", "aW52YWxpZA"] {
        let key = SecretValue::new(bad.into());
        let endpoint = Url::parse("https://issuer.example.test/oauth/token").unwrap();
        let err = sign(&key, &Method::POST, &endpoint).unwrap_err();
        assert!(matches!(err, StoreError::Malformed(_)));
        assert!(!format!("{err:?} {err} {key:?}").contains(bad));
    }
}
