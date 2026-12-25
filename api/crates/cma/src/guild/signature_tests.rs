use super::*;
use serde::Deserialize;

/// Guild's own signing vectors, from `spec/signing/vectors.json` of the
/// Chrono Guild repository at tag `v1.0.0-draft.5` (Apache-2.0). One thing
/// is changed: the prefix is taken off each secret, so that nothing in the
/// file has the form of a credential, and is put back here. The secrets
/// are public test values.
const VECTORS: &str = include_str!("signing_vectors.json");

#[derive(Deserialize)]
struct Vectors {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    secrets: Vec<String>,
    webhook_id: String,
    webhook_timestamp: String,
    webhook_signature: String,
    body: String,
    now: u64,
    result: String,
}

fn judged(case: &Case) -> &'static str {
    let secrets: Vec<String> = case
        .secrets
        .iter()
        .map(|key| format!("whsec_{key}"))
        .collect();
    let keys = keys(&secrets.join(" ")).expect("the vector's secrets are well formed");
    let verified = verify(
        &keys,
        &case.webhook_id,
        &case.webhook_timestamp,
        case.body.as_bytes(),
        &case.webhook_signature,
        case.now,
    );
    match verified {
        Ok(()) => "valid",
        Err(Refusal::MalformedTimestamp) => "malformed_timestamp",
        Err(Refusal::NoMatch) => "no_match",
        Err(Refusal::OutsideTolerance) => "outside_tolerance",
    }
}

#[test]
fn every_signing_vector_is_judged_as_it_says() {
    let vectors: Vectors = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(vectors.cases.len(), 13);
    let mut results = std::collections::BTreeMap::new();
    for case in &vectors.cases {
        assert_eq!(judged(case), case.result, "{}", case.name);
        *results.entry(case.result.as_str()).or_insert(0) += 1;
    }
    // Every way to be judged is among them.
    let expected = [
        ("malformed_timestamp", 1),
        ("no_match", 4),
        ("outside_tolerance", 2),
        ("valid", 6),
    ];
    assert_eq!(results.into_iter().collect::<Vec<_>>(), expected);
}

/// A secret as Guild writes one, its key 32 bytes of `fill`.
fn secret(fill: u8) -> String {
    format!("whsec_{}", STANDARD.encode([fill; 32]))
}

const ID: &str = "dlv_01kd2yq6v8w3x5z7a9b1c2d3e4";
const AT: u64 = 1_797_940_800;

/// The signature Guild would send for `body` under `secret`.
fn signature(secret: &str, id: &str, timestamp: &str, body: &[u8]) -> String {
    let key = keys(secret).unwrap().remove(0);
    let key = hmac::Key::new(hmac::HMAC_SHA256, &key);
    let message = [id.as_bytes(), b".", timestamp.as_bytes(), b".", body].concat();
    format!("v1,{}", STANDARD.encode(hmac::sign(&key, &message)))
}

fn checked(secrets: &str, timestamp: &str, signature: &str) -> Result<(), Refusal> {
    let keys = keys(secrets).unwrap();
    verify(&keys, ID, timestamp, b"[]", signature, AT)
}

#[test]
fn any_one_of_the_secrets_that_count_is_enough() {
    let at = AT.to_string();
    let (ours, theirs) = (secret(1), secret(2));
    let (new, old) = (
        signature(&ours, ID, &at, b"[]"),
        signature(&theirs, ID, &at, b"[]"),
    );
    let both = format!("{ours} {theirs}");
    // Either secret here, either signature there.
    let cases = [
        (ours.as_str(), new.clone()),
        (both.as_str(), new.clone()),
        (both.as_str(), old.clone()),
        (theirs.as_str(), format!("{new} {old}")),
        (ours.as_str(), format!("{old} {new}")),
    ];
    for (case, (secrets, signed)) in cases.into_iter().enumerate() {
        assert_eq!(checked(secrets, &at, &signed), Ok(()), "case {case}");
    }
    assert_eq!(checked(&ours, &at, &old), Err(Refusal::NoMatch));
}

#[test]
fn nothing_but_a_whole_v1_signature_matches() {
    let (at, ours) = (AT.to_string(), secret(1));
    let good = signature(&ours, ID, &at, b"[]");
    let tag = good.strip_prefix("v1,").unwrap();
    let bytes = STANDARD.decode(tag).unwrap();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let url_safe = base64::engine::general_purpose::URL_SAFE.encode(&bytes);
    let wrong = [
        String::new(),
        "v1,".into(),
        tag.to_owned(),
        format!("v2,{tag}"),
        format!("V1,{tag}"),
        format!("v1, {tag}"),
        format!("v1,{}", &tag[..tag.len() - 4]),
        format!("v1,{}", STANDARD.encode(&bytes[..31])),
        format!("v1,{}", STANDARD.encode([&bytes[..], &[0]].concat())),
        format!("v1,{hex}"),
        format!("sha256={hex}"),
        format!("v1,{tag},v1,{tag}"),
        format!("v1,{tag}\tv1,{tag}"),
    ];
    for (case, wrong) in wrong.into_iter().enumerate() {
        let refused = Err(Refusal::NoMatch);
        assert_eq!(checked(&ours, &at, &wrong), refused, "case {case}");
    }
    // Entries that say nothing do not spoil the one that does.
    let fine = [
        format!("  {good}  "),
        format!("v1,!!! v2,{tag} garbage {good}"),
        format!("v1,{url_safe} {good}"),
    ];
    for (case, fine) in fine.into_iter().enumerate() {
        assert_eq!(checked(&ours, &at, &fine), Ok(()), "case {case}");
    }
}

#[test]
fn the_timestamp_is_a_whole_number_of_seconds_and_nothing_else() {
    let ours = secret(1);
    for timestamp in [
        "",
        " ",
        "now",
        "1797940800.5",
        "1797940800 ",
        " 1797940800",
        "+1797940800",
        "-1",
        "0x6b2a1e00",
        "1e9",
        "18446744073709551616",
    ] {
        // Signed over exactly that text, so only the timestamp is at fault.
        let signed = signature(&ours, ID, timestamp, b"[]");
        let refused = Err(Refusal::MalformedTimestamp);
        assert_eq!(checked(&ours, timestamp, &signed), refused, "{timestamp:?}");
    }
    // Leading zeros are still a whole number.
    let padded = format!("00{AT}");
    let signed = signature(&ours, ID, &padded, b"[]");
    assert_eq!(checked(&ours, &padded, &signed), Ok(()));
}

#[test]
fn the_secrets_are_read_only_when_all_of_them_are_whole() {
    let count = |configured: &str| keys(configured).map(|keys| keys.len());
    let (ours, theirs) = (secret(1), secret(2));
    assert_eq!(count(&ours), Some(1));
    assert_eq!(count(&format!("{ours},{theirs}")), Some(2));
    assert_eq!(count(&format!(" {ours}\n{theirs} ,")), Some(2));
    let most = [ours.as_str(); MAX_SECRETS];
    assert_eq!(count(&most.join(" ")), Some(MAX_SECRETS));
    assert_eq!(keys(&ours).unwrap()[0].as_slice(), [1; 32]);

    let bare = ours.strip_prefix("whsec_").unwrap();
    let wrong = [
        String::new(),
        " , ".into(),
        "whsec_".into(),
        bare.to_owned(),
        format!("WHSEC_{bare}"),
        format!("whsec_{}", &bare[..bare.len() - 1]),
        "whsec_not base64".into(),
        "whsec_AAEC_w==".into(),
        format!("{ours} whsec_"),
        [ours.as_str(); MAX_SECRETS + 1].join(" "),
    ];
    // A failure names the case and never what was configured.
    for (case, wrong) in wrong.into_iter().enumerate() {
        assert_eq!(count(&wrong), None, "case {case}");
    }
}
