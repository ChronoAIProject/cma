use crate::{error, labels, rejects, strict, wire};
use cma_types::{
    resource_access::*, AgentId, LaunchId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use sha2::{Digest, Sha256};
use std::time::{Duration, UNIX_EPOCH};

fn id(value: &str) -> SubjectId {
    SubjectId::new(value)
}
fn person() -> ResourceOwner {
    ResourceOwner::Person { subject: id("p") }
}
fn agent() -> ResourceSelector {
    ResourceSelector::Agent {
        agent_id: AgentId("a".into()),
    }
}
fn sandbox() -> ResourceSelector {
    ResourceSelector::Sandbox {
        sandbox_id: SandboxId("s".into()),
    }
}
fn human() -> ResourceActor {
    ResourceActor::Human { subject: id("p") }
}
fn share() -> ResourceShare {
    ResourceShare {
        id: "r".into(),
        owner: person(),
        selector: agent(),
        target_org_id: id("o"),
        link: None,
        mode: ShareMode::OrgRoles,
        issuer_actor: human(),
        created_at: "1970-01-01T00:00:01Z".into(),
        revoked_at: None,
        revision: 1,
    }
}
fn link() -> AgentShareLink {
    AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "0".repeat(64),
        accepted_subjects: vec![id("p")],
    }
}
fn by_link() -> ResourceShare {
    ResourceShare {
        link: Some(link()),
        target_org_id: id(""),
        mode: ShareMode::ViewWrite,
        ..share()
    }
}
fn scope() -> ResourceScope {
    ResourceScope {
        sandbox_id: SandboxId("s".into()),
        agent_id: Some(AgentId("a".into())),
        owner: person(),
        sharing_isolation: SharingIsolation::Unproved,
    }
}

#[test]
fn context_and_errors() {
    assert_eq!(MAX_MEMBERSHIP_AGE, Duration::from_secs(60));
    assert_eq!(MAX_ACTIVE_RESOURCE_SHARES, 128);
    use MembershipError::*;
    error(
        NotMember,
        "organization membership is not available to this principal",
    );
    error(
        InvalidEvidence,
        "organization authorization evidence is invalid",
    );
    error(
        Unavailable,
        "organization authorization is unavailable; retry after the identity provider recovers",
    );
    use AccessError::*;
    error(NotFound, "resource not found");
    error(
        Forbidden,
        "this visible resource does not permit the requested operation",
    );
    error(
        RevalidationRequired,
        "current organization authorization is required",
    );
    error(UnsafeInteractiveShare,"interactive Agent sharing requires independent isolation or a compatible whole-Sandbox grant");
    for issuer in ["", " \u{2003}", " a "] {
        for subject in ["", " ", "s"] {
            for cid in ["", "\t", "x"] {
                let c = CredentialContext {
                    issuer: issuer.into(),
                    subject: id(subject),
                    credential_id: cid.into(),
                };
                assert_eq!(c.clone(), c);
                assert_eq!(
                    c.validate(),
                    if issuer == " a " && subject == "s" && cid == "x" {
                        Ok(())
                    } else {
                        Err(InvalidEvidence)
                    }
                );
            }
        }
    }
    use CredentialSource::*;
    for grant in ["", "x", "id\0y", &"é".repeat(1024)] {
        let grant_digest =
            Sha256::digest([b"cma-delegated-custody\0".as_slice(), grant.as_bytes()].concat())
                .into();
        assert_eq!(
            CredentialSource::delegated(grant),
            Delegated { grant_digest }
        );
        assert_ne!(
            CredentialSource::delegated(grant),
            IdentityProxy { grant_digest }
        );
    }
    let forms = [
        Retained,
        Binding,
        Independent { expires_at: None },
        Independent {
            expires_at: Some(UNIX_EPOCH),
        },
        RequestBoundRead {
            expires_at: UNIX_EPOCH,
        },
    ];
    for (i, a) in forms.into_iter().enumerate() {
        for (j, b) in forms.into_iter().enumerate() {
            assert_eq!(a == b, i == j);
        }
        assert!(!format!("{a:?}").is_empty());
    }
    assert_eq!(format!("{:?}", AccessPurpose::Read), "Read");
    let purpose = AccessPurpose::Mutation {
        started_at: UNIX_EPOCH,
    };
    let AccessPurpose::Mutation { started_at } = purpose else {
        panic!()
    };
    assert_eq!(started_at, UNIX_EPOCH);
}

#[test]
fn actor_and_owner_forms() {
    strict(&person(), r#"{"kind":"person","subject":"p"}"#);
    strict(
        &ResourceOwner::Organization { subject: id("p") },
        r#"{"kind":"organization","subject":"p"}"#,
    );
    rejects::<ResourceOwner>(&[r#"{"kind":"actor","subject":"p"}"#, r#"{"kind":"person"}"#]);
    strict(&human(), r#"{"kind":"human","subject":"p"}"#);
    assert_eq!(human().ordinary_subject(), Some(&id("p")));
    let api = ResourceActor::Api {
        subject: id("p"),
        delegation_id: None,
    };
    strict(&api, r#"{"kind":"api","subject":"p","delegation_id":null}"#);
    assert_eq!(api.ordinary_subject(), Some(&id("p")));
    assert_eq!(
        serde_json::from_str::<ResourceActor>(r#"{"kind":"api","subject":"p"}"#).unwrap(),
        api
    );
    let api = ResourceActor::Api {
        subject: id("p"),
        delegation_id: Some("d".into()),
    };
    strict(&api, r#"{"kind":"api","subject":"p","delegation_id":"d"}"#);
    let trigger = ResourceActor::Trigger {
        subject: id("p"),
        launch_id: LaunchId("l".into()),
    };
    strict(
        &trigger,
        r#"{"kind":"trigger","subject":"p","launch_id":"l"}"#,
    );
    let channel = ResourceActor::Channel {
        bridge_id: "b".into(),
        grant_id: "g".into(),
        platform: "p".into(),
        chat_id: "c".into(),
        sender_id: "s".into(),
    };
    strict(
        &channel,
        r#"{"kind":"channel","bridge_id":"b","grant_id":"g","platform":"p","chat_id":"c","sender_id":"s"}"#,
    );
    assert_eq!(channel.ordinary_subject(), None);
    assert_eq!(trigger.ordinary_subject(), None);
    rejects::<ResourceActor>(&[
        r#"{"kind":"other"}"#,
        r#"{"kind":"api","subject":"s","delegation_id":1}"#,
    ]);
    for (s, ok) in [
        ("", false),
        ("\u{2003}", false),
        (" s ", true),
        ("x\0", true),
        ("s", true),
    ] {
        let human = ResourceActor::Human { subject: id(s) };
        assert_eq!(human.ordinary_subject().is_some(), ok);
        for (d, valid) in [
            ("", false),
            (" x", false),
            ("x ", false),
            ("x\0y", false),
            ("x\u{80}y", false),
            ("x", true),
            ("a b", true),
            (&"x".repeat(255), true),
            (&"é".repeat(128), true),
            (&"x".repeat(257), false),
        ] {
            let actor = ResourceActor::Api {
                subject: id(s),
                delegation_id: Some(d.into()),
            };
            assert_eq!(
                actor.ordinary_subject().cloned(),
                (ok && valid).then(|| id(s))
            );
        }
    }
}

#[test]
fn role_capability_and_target_forms() {
    use ResourceCapability::*;
    labels(&[
        (OrganizationRole::Admin, "admin"),
        (OrganizationRole::Member, "member"),
        (OrganizationRole::Viewer, "viewer"),
    ]);
    labels(&[
        (ShareMode::View, "view"),
        (ShareMode::ViewWrite, "view_write"),
        (ShareMode::OrgRoles, "org_roles"),
    ]);
    let caps = [
        (ViewDetails, "view_details"),
        (ViewHistory, "view_history"),
        (ViewArtifacts, "view_artifacts"),
        (ViewFiles, "view_files"),
        (Interact, "interact"),
        (ResolveApproval, "resolve_approval"),
        (OperateAgent, "operate_agent"),
        (ManageSandbox, "manage_sandbox"),
        (ManageBridge, "manage_bridge"),
        (ManageSharing, "manage_sharing"),
    ];
    labels(&caps);
    assert!(caps
        .windows(2)
        .all(|w| w[0].0 < w[1].0 && w[0].0.cmp(&w[1].0).is_lt()));
    for (selector, target, form) in [
        (
            agent(),
            ResourceTarget::Agent {
                agent_id: AgentId("a".into()),
            },
            r#"{"kind":"agent","agent_id":"a"}"#,
        ),
        (
            sandbox(),
            ResourceTarget::Sandbox {
                sandbox_id: SandboxId("s".into()),
            },
            r#"{"kind":"sandbox","sandbox_id":"s"}"#,
        ),
    ] {
        strict(&selector, form);
        strict(&target, form);
        assert_eq!(selector.target(), target);
        assert!(selector.covers(&scope()));
    }
    strict(
        &ResourceTarget::Workspace {
            workspace_id: WorkspaceId("w".into()),
        },
        r#"{"kind":"workspace","workspace_id":"w"}"#,
    );
    strict(
        &ResourceTarget::Worktree {
            worktree_id: WorktreeId("t".into()),
        },
        r#"{"kind":"worktree","worktree_id":"t"}"#,
    );
    rejects::<ResourceTarget>(&[
        r#"{"kind":"unknown"}"#,
        r#"{"kind":"agent","sandbox_id":"s"}"#,
    ]);
    rejects::<ResourceSelector>(&[
        r#"{"kind":"workspace","workspace_id":"w"}"#,
        r#"{"kind":"sandbox"}"#,
    ]);
    let mut current = scope();
    assert_eq!(current.clone(), current);
    current.agent_id = None;
    assert!(!agent().covers(&current));
    assert!(sandbox().covers(&current));
    current.agent_id = Some(AgentId("b".into()));
    assert!(!agent().covers(&current));
    current = scope();
    current.sandbox_id = SandboxId("z".into());
    assert!(!sandbox().covers(&current));
    assert!(agent().covers(&current));
}

#[test]
fn audit_forms() {
    use ResourceAuthorizationBasis::*;
    let grant = ResourceGrantObservation {
        id: "g".into(),
        revision: u64::MAX,
        mode: ShareMode::View,
        selector: agent(),
    };
    let text = r#"{"id":"g","revision":18446744073709551615,"mode":"view","selector":{"kind":"agent","agent_id":"a"}}"#;
    strict(&grant, text);
    for (basis, name) in [
        (PersonalOwner, "personal_owner"),
        (GlobalOperator, "global_operator"),
    ] {
        wire(&basis, &format!(r#"{{"kind":"{name}"}}"#));
        assert_eq!(
            serde_json::from_str::<ResourceAuthorizationBasis>(&format!(
                r#"{{"kind":"{name}","extra":1}}"#
            ))
            .unwrap(),
            basis
        );
    }
    strict(
        &ExternalBinding {
            binding_id: "b".into(),
            generation: 0,
        },
        r#"{"kind":"external_binding","binding_id":"b","generation":0}"#,
    );
    strict(
        &ShareRecipient {
            subject: id("s"),
            share: grant.clone(),
        },
        &format!(r#"{{"kind":"share_recipient","subject":"s","share":{text}}}"#),
    );
    for (share, form) in [(None, "null"), (Some(grant), text)] {
        strict(
            &Organization {
                issuer: "i".into(),
                organization: id("o"),
                role: OrganizationRole::Viewer,
                observed_at: "a".into(),
                expires_at: "b".into(),
                share,
            },
            &format!(
                r#"{{"kind":"organization","issuer":"i","organization":"o","role":"viewer","observed_at":"a","expires_at":"b","share":{form}}}"#
            ),
        );
    }
    rejects::<ResourceAuthorizationBasis>(&[
        r#"{"kind":"unrecognized"}"#,
        r#"{"kind":"external_binding","generation":-1}"#,
    ]);
    let audit = ResourceAuthorityObservation {
        capabilities: vec![ResourceCapability::ViewFiles, ResourceCapability::Interact],
        basis: PersonalOwner,
    };
    strict(
        &audit,
        r#"{"capabilities":["view_files","interact"],"basis":{"kind":"personal_owner"}}"#,
    );
}

fn org() -> AgentShareAudience {
    AgentShareAudience::Organization {
        organization_id: id("o"),
    }
}
fn users(n: usize) -> Vec<SubjectId> {
    (0..n).map(|i| id(&i.to_string())).collect()
}

#[test]
fn audience_and_link_limits() {
    use AgentShareAudience::*;
    wire(&Public, r#"{"kind":"public"}"#);
    assert_eq!(
        serde_json::from_str::<AgentShareAudience>(r#"{"kind":"public","extra":0}"#).unwrap(),
        Public
    );
    strict(&org(), r#"{"kind":"organization","organization_id":"o"}"#);
    let named = Users {
        subjects: vec![id("p")],
    };
    strict(&named, r#"{"kind":"users","subjects":["p"]}"#);
    rejects::<AgentShareAudience>(&[
        r#"{"kind":"unknown"}"#,
        r#"{"kind":"users","subjects":false}"#,
    ]);
    assert!(Public.validate() && Public.allows_subject(&id("")));
    assert!(org().allows_subject(&id("other")));
    assert!(named.allows_subject(&id("p")) && !named.allows_subject(&id("q")));
    assert_eq!(org().organization(), Some(&id("o")));
    assert_eq!(Public.organization(), None);
    assert_eq!(named.organization(), None);
    for (s, ok) in [
        ("", false),
        (" s", false),
        ("s ", false),
        ("s\tb", false),
        ("\u{2002}s", false),
        ("a\u{7f}", false),
        ("a\u{80}", true),
        ("a b", true),
        ("a", true),
        (&"x".repeat(127), true),
        (&"é".repeat(64), true),
        (&"x".repeat(129), false),
    ] {
        assert_eq!(
            Organization {
                organization_id: id(s)
            }
            .validate(),
            ok
        );
        assert_eq!(
            Users {
                subjects: vec![id(s)]
            }
            .validate(),
            ok
        );
        assert_eq!(
            AgentShareLink {
                accepted_subjects: vec![id(s)],
                ..link()
            }
            .validate(),
            !s.is_empty() && s.len() <= 128
        );
    }
    for n in [0, 1, 99, 100, 101, 999, 1000, 1001] {
        assert_eq!(
            Users { subjects: users(n) }.validate(),
            (1..=100).contains(&n)
        );
        assert_eq!(
            AgentShareLink {
                accepted_subjects: users(n),
                ..link()
            }
            .validate(),
            n <= 1000
        );
    }
    assert!(!Users {
        subjects: vec![id("p"), id("p")]
    }
    .validate());
    assert!(!Users {
        subjects: vec![id("p"), id("")]
    }
    .validate());
    assert!(!AgentShareLink {
        accepted_subjects: vec![id("p"), id("p")],
        ..link()
    }
    .validate());
    assert!(!AgentShareLink {
        audience: Users { subjects: vec![] },
        accepted_subjects: vec![],
        ..link()
    }
    .validate());
    assert!(AgentShareLink {
        audience: named.clone(),
        ..link()
    }
    .validate());
    assert!(!AgentShareLink {
        audience: named,
        accepted_subjects: vec![id("q")],
        ..link()
    }
    .validate());
    assert!(!AgentShareLink {
        token_sha256: "bad".into(),
        ..link()
    }
    .validate());
    for len in [0, 1, 63, 64, 65] {
        assert_eq!(digest_valid(&"0".repeat(len)), len == 64);
    }
    for b in 0..=127u8 {
        let mut s = "0".repeat(63);
        s.push(char::from(b));
        assert_eq!(digest_valid(&s), b"0123456789abcdef".contains(&b));
    }
    assert!(!digest_valid(&"é".repeat(32)));
}

#[test]
fn share_records_and_recipients() {
    let link_text = format!(
        r#"{{"audience":{{"kind":"public"}},"token_sha256":"{}","accepted_subjects":["p"]}}"#,
        "0".repeat(64)
    );
    strict(&link(), &link_text);
    let old = r#"{"id":"r","owner":{"kind":"person","subject":"p"},"selector":{"kind":"agent","agent_id":"a"},"target_org_id":"o","mode":"org_roles","issuer_actor":{"kind":"human","subject":"p"},"created_at":"1970-01-01T00:00:01Z","revoked_at":null,"revision":1}"#;
    strict(&share(), old);
    strict(
        &by_link(),
        &old.replace(
            r#""o","mode":"org_roles""#,
            &format!(r#""","link":{link_text},"mode":"view_write""#),
        ),
    );
    let revoked = ResourceShare {
        revoked_at: Some("now".into()),
        ..share()
    };
    strict(&revoked, &old.replace("null", r#""now""#));
    rejects::<ResourceShare>(&[&old.replace("null", "2"), &old.replace(":1}", ":-1}")]);
    assert_eq!(share().organization_recipient(), Some(&id("o")));
    assert!(share().incoming_for(&id("any"), &[id("x"), id("o")]));
    assert!(!share().incoming_for(&id("o"), &[]));
    for audience in [
        AgentShareAudience::Public,
        org(),
        AgentShareAudience::Users {
            subjects: vec![id("p")],
        },
    ] {
        let mut row = by_link();
        row.link.as_mut().unwrap().audience = audience.clone();
        assert_eq!(row.organization_recipient(), audience.organization());
        assert_eq!(row.incoming_for(&id("p"), &[]), audience != org());
        assert!(row.incoming_for(&id("p"), &[id("o")]));
        assert!(!row.incoming_for(&id("q"), &[id("o")]));
        assert!(!row.incoming_for(&id("q"), &[]));
    }
}

#[test]
fn share_validation() {
    let s = share();
    assert!(s.validate() && by_link().validate());
    let at = "1970-01-01T00:00:01Z";
    for (revoked, ok) in [
        ("", false),
        ("1970-01-01T00:00:00Z", false),
        (at, true),
        ("1970-01-01T00:00:02Z", true),
    ] {
        assert_eq!(
            ResourceShare {
                revoked_at: Some(revoked.into()),
                ..share()
            }
            .validate(),
            ok
        );
    }
    for (revision, ok) in [
        (0, false),
        (1, true),
        (i64::MAX as u64, true),
        (1 << 63, false),
        (u64::MAX, false),
    ] {
        assert_eq!(
            ResourceShare {
                revision,
                ..share()
            }
            .validate(),
            ok
        );
    }
    for v in ["", " ", " \t"] {
        assert!(!ResourceShare {
            id: v.into(),
            ..share()
        }
        .validate());
        assert!(!ResourceShare {
            owner: ResourceOwner::Person { subject: id(v) },
            issuer_actor: ResourceActor::Human { subject: id(v) },
            ..share()
        }
        .validate());
        assert!(!ResourceShare {
            target_org_id: id(v),
            ..share()
        }
        .validate());
        assert!(!ResourceShare {
            selector: ResourceSelector::Agent {
                agent_id: AgentId(v.into())
            },
            ..share()
        }
        .validate());
        assert!(!ResourceShare {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId(v.into())
            },
            ..share()
        }
        .validate());
    }
    for invalid in [
        ResourceShare {
            owner: ResourceOwner::Organization { subject: id("p") },
            ..share()
        },
        ResourceShare {
            issuer_actor: ResourceActor::Human {
                subject: id("other"),
            },
            ..share()
        },
        ResourceShare {
            created_at: "bad".into(),
            ..share()
        },
        ResourceShare {
            mode: ShareMode::ViewWrite,
            ..share()
        },
        ResourceShare {
            target_org_id: id(" "),
            ..by_link()
        },
        ResourceShare {
            selector: sandbox(),
            ..by_link()
        },
        ResourceShare {
            mode: ShareMode::OrgRoles,
            ..by_link()
        },
        ResourceShare {
            link: Some(AgentShareLink {
                token_sha256: String::new(),
                ..link()
            }),
            ..by_link()
        },
    ] {
        assert!(!invalid.validate(), "{invalid:?}");
    }
    assert!(ResourceShare {
        issuer_actor: ResourceActor::Api {
            subject: id("p"),
            delegation_id: Some("d".into())
        },
        ..share()
    }
    .validate());
    assert!(ResourceShare {
        mode: ShareMode::View,
        ..by_link()
    }
    .validate());
}

#[test]
fn interaction_requires_matching_evidence() {
    use AccessError::*;
    let current = scope();
    let whole = ResourceShare {
        selector: sandbox(),
        ..share()
    };
    let isolated = ResourceScope {
        sharing_isolation: SharingIsolation::IndependentlyIsolated,
        ..scope()
    };
    let check = |s: &ResourceShare, c: &ResourceScope| s.require_safe_interaction(c, &[]);
    assert_eq!(check(&share(), &current), Err(UnsafeInteractiveShare));
    assert_eq!(check(&share(), &isolated), Ok(()));
    assert_eq!(check(&by_link(), &current), Ok(()));
    assert_eq!(check(&whole, &current), Ok(()));
    assert_eq!(
        check(
            &ResourceShare {
                mode: ShareMode::View,
                ..share()
            },
            &current
        ),
        Ok(())
    );
    assert_eq!(
        check(
            &ResourceShare {
                revision: 0,
                ..by_link()
            },
            &isolated
        ),
        Err(NotFound)
    );
    assert_eq!(
        check(
            &share(),
            &ResourceScope {
                agent_id: None,
                ..isolated.clone()
            }
        ),
        Err(NotFound)
    );
    let wrong_owner = ResourceOwner::Person {
        subject: id("other"),
    };
    assert_eq!(
        check(
            &share(),
            &ResourceScope {
                owner: wrong_owner.clone(),
                ..isolated
            }
        ),
        Err(NotFound)
    );
    assert_eq!(
        check(
            &ResourceShare {
                id: "".into(),
                ..share()
            },
            &ResourceScope {
                agent_id: None,
                owner: wrong_owner.clone(),
                ..scope()
            }
        ),
        Err(NotFound)
    );
    for incompatible in [
        ResourceShare {
            revision: 0,
            ..whole.clone()
        },
        ResourceShare {
            owner: wrong_owner,
            issuer_actor: ResourceActor::Human {
                subject: id("other"),
            },
            ..whole.clone()
        },
        ResourceShare {
            target_org_id: id("other"),
            ..whole.clone()
        },
        ResourceShare {
            mode: ShareMode::View,
            ..whole.clone()
        },
        ResourceShare {
            revoked_at: Some(whole.created_at.clone()),
            ..whole.clone()
        },
        ResourceShare {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("z".into()),
            },
            ..whole.clone()
        },
        share(),
    ] {
        assert_eq!(
            share().require_safe_interaction(&current, std::slice::from_ref(&incompatible)),
            Err(UnsafeInteractiveShare)
        );
        assert_eq!(
            share().require_safe_interaction(&current, &[incompatible, whole.clone()]),
            Ok(())
        );
    }
}
