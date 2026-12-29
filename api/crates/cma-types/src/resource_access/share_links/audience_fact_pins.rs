use super::{
    audience_facts, id_facts, share_link_accepted_inputs, AgentShareAudience, AgentShareLink,
    Audience, SubjectId,
};

#[test]
fn audience_facts_borrow_original_bytes_through_first_excess() {
    let public = AgentShareAudience::Public;
    let (kind, facts) = audience_facts(&public);
    assert!(matches!(kind, Audience::Public));
    assert!(facts.is_empty());

    let organization = AgentShareAudience::Organization {
        organization_id: SubjectId::new(" \u{2002}Å\u{a0}"),
    };
    let (kind, facts) = audience_facts(&organization);
    assert!(matches!(kind, Audience::Organization));
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].bytes, &[32, 226, 128, 130, 195, 133, 194, 160]);
    assert_eq!(facts[0].trimmed, 2);
    assert!(std::ptr::eq(
        facts[0].bytes,
        organization.organization().unwrap().as_str().as_bytes()
    ));

    let users = AgentShareAudience::Users {
        subjects: (0..99)
            .map(|index| SubjectId::new(format!("user-{index}")))
            .chain([
                SubjectId::new("user-0"),
                SubjectId::new("\u{2002}Bé\u{a0}"),
                SubjectId::new("beyond-first-excess"),
            ])
            .collect(),
    };
    let (kind, facts) = audience_facts(&users);
    assert!(matches!(kind, Audience::Users));
    assert_eq!(facts.len(), 101);
    let AgentShareAudience::Users { subjects } = &users else {
        unreachable!()
    };
    for (fact, input) in facts.iter().zip(subjects) {
        assert!(std::ptr::eq(fact.bytes, input.as_str().as_bytes()));
    }
    assert_eq!(facts[0].bytes, b"user-0");
    assert_eq!(facts[99].bytes, b"user-0");
    assert_eq!(facts[100].bytes, &[226, 128, 130, 66, 195, 169, 194, 160]);
    assert_eq!(facts[100].trimmed, 3);
}

#[test]
fn accepted_selection_borrows_ordered_duplicates_through_first_excess() {
    let padded = SubjectId::new("\u{2002}Bé\u{a0}");
    let mut link = AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "0".repeat(64),
        accepted_subjects: (0..999)
            .map(|index| SubjectId::new(format!("accepted-{index}")))
            .collect(),
    };
    link.accepted_subjects.push(padded.clone());
    assert!(link.validate());
    link.accepted_subjects.push(padded);
    link.accepted_subjects
        .push(SubjectId::new("beyond-first-excess"));

    let selected = share_link_accepted_inputs(&link);
    assert_eq!(selected.len(), 1001);
    assert!(std::ptr::eq(selected, &link.accepted_subjects[..1001]));
    assert_eq!(selected[999], selected[1000]);
    let excess = id_facts(&selected[1000]);
    assert_eq!(excess.bytes, &[226, 128, 130, 66, 195, 169, 194, 160]);
    assert_eq!(excess.trimmed, 3);
    assert!(!link.validate());
}
