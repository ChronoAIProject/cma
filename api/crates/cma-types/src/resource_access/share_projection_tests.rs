use super::*;
use crate::resource_access::{AgentShareAudience, AgentShareLink};

#[test]
fn person_projection_borrows_the_original_text() {
    for text in ["", " \t", " Owñer "] {
        let owner = ResourceOwner::Person {
            subject: SubjectId(text.into()),
        };
        let ResourceOwner::Person { subject } = &owner else {
            unreachable!();
        };
        let projected = person_id(&owner).unwrap();
        assert_eq!(projected, text);
        assert!(std::ptr::eq(projected, subject.as_str()));
        assert_eq!(
            person_id(&ResourceOwner::Organization {
                subject: SubjectId(text.into()),
            }),
            None
        );
    }
}

#[test]
fn grant_projection_borrows_fields_even_when_invalid() {
    let share = ResourceShare {
        id: "grant".into(),
        owner: ResourceOwner::Person {
            subject: SubjectId(" \t".into()),
        },
        selector: ResourceSelector::Sandbox {
            sandbox_id: SandboxId("".into()),
        },
        target_org_id: SubjectId("  ".into()),
        mode: ShareMode::ViewWrite,
        link: Some(AgentShareLink {
            audience: AgentShareAudience::Public,
            token_sha256: String::new(),
            accepted_subjects: Vec::new(),
        }),
        issuer_actor: ResourceActor::Human {
            subject: SubjectId(" \t".into()),
        },
        created_at: "1970-01-01T00:00:01Z".into(),
        revoked_at: Some(String::new()),
        revision: 1,
    };

    let projected = grant(&share);
    assert!(!projected.valid);
    assert_eq!(projected.owner, Some(" \t"));
    assert_eq!(projected.sandbox, Some(""));
    assert_eq!(projected.target, "  ");
    assert_eq!(projected.mode, ShareMode::ViewWrite);
    assert!(projected.link);
    assert!(projected.revoked);
    let ResourceSelector::Sandbox { sandbox_id } = &share.selector else {
        unreachable!();
    };
    assert!(std::ptr::eq(
        projected.sandbox.unwrap(),
        sandbox_id.as_str()
    ));
    assert!(std::ptr::eq(projected.target, share.target_org_id.as_str()));
}
