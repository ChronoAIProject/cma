use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

const ORIGIN: &str = "https://operator-fixture.invalid";
const PATH: &str = super::super::operator_http::PATH;
const BODY: &[u8] = br#"{"action":"list","request":null,"audit":null}"#;

fn keys() -> Arc<MasterKeyRing> {
    use ring::rand::SecureRandom;
    let mut material = [0; 32];
    ring::rand::SystemRandom::new().fill(&mut material).unwrap();
    Arc::new(MasterKeyRing::parse(&format!("7:{}", STANDARD.encode(material))).unwrap())
}

fn peer(ip: &str) -> SocketAddr {
    SocketAddr::new(ip.parse().unwrap(), 42000)
}

fn rewrite(keys: &MasterKeyRing, raw: &str, change: impl FnOnce(&mut Ticket)) -> String {
    let opened = open_connection(keys, PURPOSE, raw.as_bytes()).unwrap();
    let mut payload: Ticket = serde_json::from_slice(&opened.payload).unwrap();
    change(&mut payload);
    String::from_utf8(
        seal_connection(keys, PURPOSE, &serde_json::to_vec(&payload).unwrap()).unwrap(),
    )
    .unwrap()
}

fn mint(verifier: &Verifier, keys: &MasterKeyRing, now: i64) -> String {
    let raw = challenge_request(keys, ORIGIN, PATH, now).unwrap();
    let (challenge, _) = verifier
        .issue_challenge(peer("10.1.2.3"), &raw, PATH, now)
        .unwrap();
    ticket(keys, ORIGIN, PATH, BODY, now, &challenge).unwrap()
}

#[test]
fn peer_ranges_include_only_loopback_rfc1918_rfc6598_and_ula() {
    for ip in [
        "127.0.0.1",
        "127.255.255.254",
        "::1",
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.0",
        "192.168.255.255",
        "100.64.0.0",
        "100.127.255.255",
        "fc00::",
        "fdff:ffff::1",
        "::ffff:10.1.2.3",
        "::ffff:127.0.0.1",
    ] {
        assert!(private_peer(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "0.0.0.0",
        "::",
        "9.255.255.255",
        "11.0.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "192.167.255.255",
        "192.169.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "169.254.1.1",
        "fe80::1",
        "ff02::1",
        "fbff::1",
        "fe00::1",
        "224.0.0.1",
        "192.0.2.1",
        "2001:db8::1",
        "8.8.8.8",
        "::ffff:8.8.8.8",
        "::10.0.0.1",
    ] {
        assert!(!private_peer(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn v2_admits_private_peers_and_loopback_once_with_authority_key_id() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    for ip in [
        "127.0.0.1",
        "::1",
        "10.1.2.3",
        "172.20.1.2",
        "192.168.1.2",
        "100.100.1.2",
        "fd00::2",
        "::ffff:192.168.1.2",
    ] {
        let token = mint(&verifier, &keys, 1000);
        assert_eq!(
            verifier.authorize(peer(ip), &token, PATH, BODY, 1024),
            Some(7)
        );
        assert_eq!(
            verifier
                .clone()
                .authorize(peer(ip), &token, PATH, BODY, 1024),
            None
        );
    }
}

#[test]
fn forward_clock_skew_is_bounded_to_five_seconds_and_tickets_remain_single_use() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    for (skew, expected) in [(3, Some(7)), (5, Some(7)), (6, None), (10, None)] {
        let token = mint(&verifier, &keys, 1000 + skew);
        assert_eq!(
            verifier.authorize(peer("10.1.2.3"), &token, PATH, BODY, 1000),
            expected,
            "forward skew: {skew}s"
        );
        assert_eq!(
            verifier.authorize(peer("10.1.2.3"), &token, PATH, BODY, 1000),
            None
        );
    }
}

#[test]
fn forward_clock_skew_does_not_extend_ticket_expiry() {
    let keys = keys();
    for (now, expected) in [(1000, Some(7)), (1027, Some(7)), (1028, None), (1029, None)] {
        let verifier = Verifier::new(keys.clone(), ORIGIN);
        let token = mint(&verifier, &keys, 1003);
        assert_eq!(
            verifier.authorize(peer("10.1.2.3"), &token, PATH, BODY, now),
            expected,
            "verification time: {now}"
        );
    }
}

#[test]
fn rejects_wrong_bindings_public_peers_and_times_without_consuming_nonce() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    for (ip, path, body, now) in [
        ("10.1.2.3", PATH, b"changed".as_slice(), 1000),
        ("10.1.2.3", super::super::drain::PATH, BODY, 1000),
        ("8.8.8.8", PATH, BODY, 1000),
        ("2001:db8::1", PATH, BODY, 1000),
        ("10.1.2.3", PATH, BODY, 994),
        ("10.1.2.3", PATH, BODY, 1025),
        ("10.1.2.3", PATH, BODY, 1026),
    ] {
        assert_eq!(verifier.authorize(peer(ip), &token, path, body, now), None);
    }
    for change in [
        (|t: &mut Ticket| t.deployment = digest(b"https://other.invalid")) as fn(&mut Ticket),
        |t| t.method = "GET".into(),
        |t| t.purpose = "cmaeg_replica_operator_v1".into(),
        |t| t.expires_at = t.issued_at + 26,
        |t| t.expires_at = t.issued_at,
        |t| t.expires_at = t.issued_at - 1,
        |t| t.issued_at = i64::MIN,
        |t| t.expires_at = i64::MAX,
        |t| t.nonce = [0; 16],
    ] {
        let changed = rewrite(&keys, &token, change);
        assert_eq!(
            verifier.authorize(peer("10.1.2.3"), &changed, PATH, BODY, 1000),
            None
        );
    }
    let other = Verifier::new(keys.clone(), "https://other.invalid");
    assert_eq!(
        other.authorize(peer("10.1.2.3"), &token, PATH, BODY, 1000),
        None
    );
    assert_eq!(
        Verifier::new(self::keys(), ORIGIN).authorize(peer("10.1.2.3"), &token, PATH, BODY, 1000),
        None
    );
    for bad in [
        String::new(),
        "unsigned".into(),
        format!("{token}x"),
        "x".repeat(4097),
    ] {
        assert_eq!(
            verifier.authorize(peer("10.1.2.3"), &bad, PATH, BODY, 1000),
            None
        );
    }
    assert_eq!(
        verifier.authorize(peer("10.1.2.3"), &token, PATH, &vec![0; 8193], 1000),
        None
    );
    assert_eq!(
        verifier.authorize(peer("10.1.2.3"), &token, PATH, BODY, 1000),
        Some(7)
    );
    let challenge = Challenge {
        incarnation: verifier.incarnation,
        challenge: [1; 16],
        expires_at: i64::MAX,
    };
    assert!(ticket(&keys, ORIGIN, PATH, BODY, i64::MAX, &challenge).is_err());
}

#[test]
fn nonce_cannot_be_resealed_for_another_body_and_new_tickets_have_new_nonces() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_some());
    let resealed = rewrite(&keys, &token, |t| t.body = digest(b"other"));
    assert!(verifier
        .authorize(peer("::1"), &resealed, PATH, b"other", 1000)
        .is_none());
    let fresh = mint(&verifier, &keys, 1000);
    assert!(verifier
        .authorize(peer("::1"), &fresh, PATH, BODY, 1000)
        .is_some());
}

#[test]
fn concurrent_replays_across_clones_admit_exactly_once() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    let barrier = std::sync::Barrier::new(16);
    let accepted = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..16)
            .map(|_| {
                let verifier = verifier.clone();
                let token = &token;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    verifier
                        .authorize(peer("10.1.2.3"), token, PATH, BODY, 1000)
                        .is_some()
                })
            })
            .collect();
        tasks
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|accepted| *accepted)
            .count()
    });
    assert_eq!(accepted, 1);
}

#[test]
fn capacity_fails_closed_reclaims_expired_entries_and_resists_clock_rollback() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    let raw = challenge_request(&keys, ORIGIN, PATH, 1000).unwrap();
    for _ in 1..MAX_CHALLENGES {
        assert!(verifier
            .issue_challenge(peer("::1"), &raw, PATH, 1000)
            .is_some());
    }
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_none());
    assert_eq!(
        verifier.challenges.lock().unwrap().pending.len(),
        MAX_CHALLENGES
    );
    // A full table still allows consuming an outstanding challenge, freeing one slot.
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_some());
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_none());
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_some());
    let later = mint(&verifier, &keys, 1025);
    assert_eq!(verifier.challenges.lock().unwrap().pending.len(), 1);
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_none());
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_none());
    assert!(verifier
        .authorize(peer("::1"), &later, PATH, BODY, 1025)
        .is_some());
}

#[test]
fn poisoned_replay_state_refuses_authorization() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    let replay = verifier.challenges.clone();
    let _ = std::thread::spawn(move || {
        let _guard = replay.lock().unwrap();
        panic!("synthetic poisoned cache");
    })
    .join();
    let raw = challenge_request(&keys, ORIGIN, PATH, 1000).unwrap();
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_none());
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_none());
}

#[path = "operator_challenge_auth_tests.rs"]
mod challenges;
