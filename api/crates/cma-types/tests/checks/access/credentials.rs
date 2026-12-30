use super::*;
use crate::{cloned, distinct};

#[test]
fn public_nonblank_uses_unicode_whitespace() {
    assert!(!cma_types::nonblank(""));
    assert!(!cma_types::nonblank("\t\u{2003}\u{00a0}"));
    assert!(cma_types::nonblank("\u{2003}é\u{00a0}"));
}

#[test]
fn context_scope_and_error_variants() {
    let context = |issuer: &str, subject: &str, credential: &str| CredentialContext {
        issuer: issuer.into(),
        subject: id(subject),
        credential_id: credential.into(),
    };
    distinct(|| {
        [
            context("i", "s", "c"),
            context("j", "s", "c"),
            context("i", "t", "c"),
            context("i", "s", "d"),
        ]
    });
    assert_eq!(
        format!("{:?}", context("i", "s", "c")),
        r#"CredentialContext { issuer: "i", subject: SubjectId("s"), credential_id: "c" }"#
    );
    use SharingIsolation::*;
    distinct(|| [Unproved, IndependentlyIsolated]);
    for (value, debug) in [
        (Unproved, "Unproved"),
        (IndependentlyIsolated, "IndependentlyIsolated"),
    ] {
        assert_eq!(cloned(&value), value);
        assert_eq!(format!("{value:?}"), debug);
    }
    distinct(|| {
        [
            scope(),
            ResourceScope {
                sandbox_id: SandboxId("t".into()),
                ..scope()
            },
            ResourceScope {
                agent_id: Some(AgentId("b".into())),
                ..scope()
            },
            ResourceScope {
                owner: ResourceOwner::Person { subject: id("q") },
                ..scope()
            },
            ResourceScope {
                sharing_isolation: IndependentlyIsolated,
                ..scope()
            },
        ]
    });
    assert_eq!(
        format!("{:?}", scope()),
        r#"ResourceScope { sandbox_id: SandboxId("s"), agent_id: Some(AgentId("a")), owner: Person { subject: SubjectId("p") }, sharing_isolation: Unproved }"#
    );
    use MembershipError::*;
    distinct(|| [NotMember, InvalidEvidence, Unavailable]);
    use AccessError::*;
    distinct(|| {
        [
            Forbidden,
            NotFound,
            RevalidationRequired,
            UnsafeInteractiveShare,
        ]
    });
}

#[test]
fn credential_payloads_and_access_purpose() {
    let at = UNIX_EPOCH + Duration::from_nanos(7);
    let later = at + Duration::from_nanos(1);
    let read: AccessPurpose = AccessPurpose::Read;
    let write = AccessPurpose::Mutation { started_at: at };
    assert!(matches!(cloned(&read), AccessPurpose::Read));
    let AccessPurpose::Mutation { started_at } = cloned(&write) else {
        panic!("lost mutation")
    };
    assert_eq!(started_at, at);
    assert_eq!(format!("{read:?}"), "Read");
    assert_eq!(
        format!("{write:?}"),
        format!("Mutation {{ started_at: {at:?} }}")
    );
    use CredentialSource::*;
    let bytes = std::array::from_fn(|i| i as u8);
    let mut changed = bytes;
    changed[31] = 0;
    let delegated = |grant_digest| Delegated { grant_digest };
    let proxy = |grant_digest| IdentityProxy { grant_digest };
    let independent = |expires_at| Independent { expires_at };
    let bound = |expires_at| RequestBoundRead { expires_at };
    distinct(|| {
        [
            Retained,
            Binding,
            independent(None),
            independent(Some(at)),
            independent(Some(later)),
            bound(at),
            bound(later),
            delegated(bytes),
            delegated(changed),
            proxy(bytes),
            proxy(changed),
        ]
    });
    for (source, expected) in [
        (Retained, "Retained".to_owned()),
        (Binding, "Binding".to_owned()),
        (
            independent(None),
            "Independent { expires_at: None }".to_owned(),
        ),
        (
            independent(Some(at)),
            format!("Independent {{ expires_at: Some({at:?}) }}"),
        ),
        (
            bound(at),
            format!("RequestBoundRead {{ expires_at: {at:?} }}"),
        ),
        (
            delegated(bytes),
            format!("Delegated {{ grant_digest: {bytes:?} }}"),
        ),
        (
            proxy(bytes),
            format!("IdentityProxy {{ grant_digest: {bytes:?} }}"),
        ),
    ] {
        assert_eq!(cloned(&source), source);
        assert_eq!(format!("{source:?}"), expected);
    }
}

#[test]
fn credential_text_fields_are_checked_independently() {
    let evidence = |issuer: &str, subject: &str, credential_id: &str| CredentialContext {
        issuer: issuer.into(),
        subject: id(subject),
        credential_id: credential_id.into(),
    };
    assert_eq!(evidence(" i ", "\u{a0}s", "c\u{2003}").validate(), Ok(()));
    let blank = "\u{2003}\u{85}";
    for context in [
        evidence(blank, "s", "c"),
        evidence("i", blank, "c"),
        evidence("i", "s", blank),
        evidence("i", "s", ""),
    ] {
        assert_eq!(context.validate(), Err(MembershipError::InvalidEvidence));
    }
}
