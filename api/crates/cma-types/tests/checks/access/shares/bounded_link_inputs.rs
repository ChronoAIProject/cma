use super::{by_link, id, link, org, users, AgentShareAudience, AgentShareLink, SubjectId};

#[test]
fn first_excess_recipient_refuses_share_link() {
    let validate_audience: fn(&AgentShareAudience) -> bool = AgentShareAudience::validate;
    let validate_link: fn(&AgentShareLink) -> bool = AgentShareLink::validate;

    for (count, valid) in [(100, true), (101, false), (102, false), (4096, false)] {
        let audience = AgentShareAudience::Users {
            subjects: users(count),
        };
        assert_eq!(validate_audience(&audience), valid, "{count} named users");
        let candidate = AgentShareLink {
            audience,
            accepted_subjects: vec![id("99")],
            ..link()
        };
        assert_eq!(validate_link(&candidate), valid, "{count} named link users");
        let mut share = by_link();
        share.link = Some(candidate);
        assert_eq!(share.validate(), valid, "{count} names on a share record");
    }

    for audience in [AgentShareAudience::Public, org()] {
        for (count, valid) in [(0, true), (1000, true), (1001, false), (1002, false)] {
            let candidate = AgentShareLink {
                audience: audience.clone(),
                accepted_subjects: users(count),
                ..link()
            };
            assert_eq!(validate_link(&candidate), valid, "{count} accepted users");
        }
    }
}

#[test]
fn share_link_recipient_bytes_are_compared_verbatim() {
    let texts = ["Name", "name", "É", "E\u{301}", "a\u{2002}b", "\u{200b}"];
    let names: Vec<_> = texts.into_iter().map(id).collect();
    let audience = AgentShareAudience::Users {
        subjects: names.clone(),
    };
    assert!(audience.validate());
    assert!(AgentShareLink {
        audience: audience.clone(),
        accepted_subjects: names.iter().rev().cloned().collect(),
        ..link()
    }
    .validate());
    for absent in ["NAME", "É\u{a0}", "é", "\0"] {
        assert!(!AgentShareLink {
            audience: audience.clone(),
            accepted_subjects: vec![names[0].clone(), id(absent)],
            ..link()
        }
        .validate());
    }
    assert!(!AgentShareLink {
        audience,
        accepted_subjects: vec![names[0].clone(), names[1].clone(), names[0].clone()],
        ..link()
    }
    .validate());

    let accepted: Vec<SubjectId> = ["Name", "name", "\u{2002}Name\u{a0}", "\0", "\u{2002}"]
        .into_iter()
        .map(id)
        .collect();
    for audience in [AgentShareAudience::Public, org()] {
        let mut candidate = AgentShareLink {
            audience,
            accepted_subjects: accepted.clone(),
            ..link()
        };
        assert!(candidate.validate());
        candidate.accepted_subjects.push(id("\u{2002}Name\u{a0}"));
        assert!(!candidate.validate());
    }
}

#[test]
fn share_link_membership_reads_past_validation_prefixes() {
    let named = id("named-after-prefix");
    let mut subjects = users(101);
    subjects.push(named.clone());
    let audience = AgentShareAudience::Users { subjects };
    assert!(!audience.validate());
    assert!(audience.allows_subject(&named));

    let accepted = id("accepted-after-prefix");
    let mut accepted_subjects = users(1001);
    accepted_subjects.push(accepted.clone());
    let mut share = by_link();
    share.link = Some(AgentShareLink {
        audience: org(),
        accepted_subjects,
        ..link()
    });
    assert!(!share.validate());
    assert!(share.incoming_for(&accepted, &[id("other"), id("o")]));
    assert!(!share.incoming_for(&accepted, &[id("other")]));
    assert!(!share.incoming_for(&named, &[id("o")]));
}
