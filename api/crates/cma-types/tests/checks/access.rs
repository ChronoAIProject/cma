use crate::{error, labels, rejects, strict, wire};
use cma_types::{
    resource_access::*, AgentId, LaunchId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use sha2::{Digest, Sha256};
use std::time::{Duration, UNIX_EPOCH};

mod credentials;
mod shares;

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
        "NotMember",
    );
    error(
        InvalidEvidence,
        "organization authorization evidence is invalid",
        "InvalidEvidence",
    );
    error(
        Unavailable,
        "organization authorization is unavailable; retry after the identity provider recovers",
        "Unavailable",
    );
    use AccessError::*;
    error(NotFound, "resource not found", "NotFound");
    error(
        Forbidden,
        "this visible resource does not permit the requested operation",
        "Forbidden",
    );
    error(
        RevalidationRequired,
        "current organization authorization is required",
        "RevalidationRequired",
    );
    error(UnsafeInteractiveShare,"interactive Agent sharing requires independent isolation or a compatible whole-Sandbox grant", "UnsafeInteractiveShare");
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
    for grant in ["", "x", " x ", "id\0y", &"é".repeat(1024)] {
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
    assert_ne!(
        CredentialSource::delegated(" x "),
        CredentialSource::delegated("x")
    );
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
    labels(&names!(OrganizationRole;
        Admin => "admin",
        Member => "member",
        Viewer => "viewer",
    ));
    labels(&names!(ShareMode;
        View => "view",
        ViewWrite => "view_write",
        OrgRoles => "org_roles",
    ));
    let caps = names!(ResourceCapability;
        ViewDetails => "view_details",
        ViewHistory => "view_history",
        ViewArtifacts => "view_artifacts",
        ViewFiles => "view_files",
        Interact => "interact",
        ResolveApproval => "resolve_approval",
        OperateAgent => "operate_agent",
        ManageSandbox => "manage_sandbox",
        ManageBridge => "manage_bridge",
        ManageSharing => "manage_sharing",
    );
    labels(&caps);
    crate::ordered(&caps);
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
    for value in [" a ", " AbC "] {
        let agent_id = AgentId(value.into());
        let sandbox_id = SandboxId(value.into());
        assert_eq!(
            ResourceSelector::Agent {
                agent_id: agent_id.clone()
            }
            .target(),
            ResourceTarget::Agent { agent_id }
        );
        assert_eq!(
            ResourceSelector::Sandbox {
                sandbox_id: sandbox_id.clone()
            }
            .target(),
            ResourceTarget::Sandbox { sandbox_id }
        );
    }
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
