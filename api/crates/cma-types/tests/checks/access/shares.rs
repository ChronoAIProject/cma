use super::*;

mod bounded_link_inputs;
mod grant_projection;
mod interaction;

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
fn later_recipients_and_wrong_organizations() {
    use AgentShareAudience::*;
    let named = Users {
        subjects: vec![id("p"), id("q")],
    };
    assert!(named.allows_subject(&id("q")));
    assert!(!share().incoming_for(&id("p"), &[id("other")]));
    for audience in [Public, named, org()] {
        let mut row = by_link();
        row.link = Some(AgentShareLink {
            audience: audience.clone(),
            accepted_subjects: vec![id("p"), id("q")],
            ..link()
        });
        assert!(row.validate());
        assert_eq!(
            row.incoming_for(&id("p"), &[id("other")]),
            audience != org()
        );
        assert!(row.incoming_for(&id("q"), &[id("other"), id("o")]));
        assert!(!row.incoming_for(&id("other"), &[id("o")]));
    }
    for (subjects, valid) in [(vec![id(" ")], true), (vec![id("p"), id("")], false)] {
        assert_eq!(
            AgentShareLink {
                accepted_subjects: subjects,
                ..link()
            }
            .validate(),
            valid
        );
    }
}
