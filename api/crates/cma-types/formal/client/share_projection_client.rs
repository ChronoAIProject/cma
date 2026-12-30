verus! {
pub fn check_interaction_person_projection() {
    let empty = ResourceOwner::Person { subject: SubjectId("".to_owned()) };
    let borrowed = person_id(&empty);
    assert(borrowed.is_some() && (borrowed->Some_0)@ == ""@); // checks interaction_person_projection with check_interaction_person_projection in checks::access::shares::grant_projection::interaction_distinguishes_person_and_organization_owner

    let padded = ResourceOwner::Person { subject: SubjectId(" \t".to_owned()) };
    let borrowed = person_id(&padded);
    assert(borrowed.is_some() && (borrowed->Some_0)@ == " \t"@);

    let org = ResourceOwner::Organization { subject: SubjectId(" \t".to_owned()) };
    let absent = person_id(&org);
    assert(absent.is_none());
}

pub fn interaction_person_projection_literals() {
    let blank = ResourceOwner::Person { subject: SubjectId(" \t".to_owned()) };
    let org = ResourceOwner::Organization { subject: SubjectId(" \t".to_owned()) };
    assert(interaction_person_projection(&blank, Some(" \t")));
    assert(!interaction_person_projection(&blank, None));
    assert(!interaction_person_projection(&blank, Some("")));
    assert(interaction_person_projection(&org, None));
    assert(!interaction_person_projection(&org, Some(" \t")));
}

pub fn check_interaction_grant_projection() {
    let mut share = ResourceShare {
        id: "grant".to_owned(),
        owner: ResourceOwner::Person { subject: SubjectId(" Owner ".to_owned()) },
        selector: ResourceSelector::Sandbox { sandbox_id: SandboxId("".to_owned()) },
        target_org_id: SubjectId(" \t".to_owned()),
        mode: ShareMode::ViewWrite,
        link: Some(AgentShareLink {
            audience: AgentShareAudience::Public,
            token_sha256: String::new(),
            accepted_subjects: Vec::new(),
        }),
        issuer_actor: ResourceActor::Human { subject: SubjectId(" Owner ".to_owned()) },
        created_at: String::new(),
        revoked_at: Some(String::new()),
        revision: 1,
    };
    let whole = project_interaction_grant(&share, false);
    assert(whole.sandbox.is_some() && (whole.sandbox->Some_0)@ == ""@); // checks interaction_grant_projection with check_interaction_grant_projection in checks::access::shares::grant_projection::exact_share_facts_reach_interaction_safety
    assert(whole.owner.is_some() && (whole.owner->Some_0)@ == " Owner "@);
    assert(whole.target@ == " \t"@ && whole.mode == ShareMode::ViewWrite);
    assert(!whole.valid && whole.link && whole.revoked);

    share.owner = ResourceOwner::Organization { subject: SubjectId(" Owner ".to_owned()) };
    share.selector = ResourceSelector::Agent { agent_id: AgentId("".to_owned()) };
    share.target_org_id = SubjectId("".to_owned());
    share.mode = ShareMode::OrgRoles;
    share.link = None;
    share.revoked_at = None;
    let narrow = project_interaction_grant(&share, true);
    assert(narrow.owner.is_none() && narrow.sandbox.is_none());
    assert(narrow.target@ == ""@ && narrow.mode == ShareMode::OrgRoles);
    assert(narrow.valid && !narrow.link && !narrow.revoked);
}

pub fn interaction_grant_projection_literals() {
    let share = ResourceShare {
        id: "grant".to_owned(),
        owner: ResourceOwner::Organization { subject: SubjectId(" Owner ".to_owned()) },
        selector: ResourceSelector::Agent { agent_id: AgentId("".to_owned()) },
        target_org_id: SubjectId("".to_owned()),
        mode: ShareMode::View,
        link: None,
        issuer_actor: ResourceActor::Human { subject: SubjectId(" Owner ".to_owned()) },
        created_at: String::new(),
        revoked_at: Some(String::new()),
        revision: 1,
    };
    let ghost projected = Grant {
        valid: true, owner: None, sandbox: None, target: "", mode: ShareMode::View,
        link: false, revoked: true,
    };
    assert(interaction_grant_projection(&share, true, projected));
    assert(!interaction_grant_projection(&share, false, projected));
    assert(!interaction_grant_projection(&share, true, Grant { revoked: false, ..projected }));
    assert(!interaction_grant_projection(&share, true, Grant { sandbox: Some(""), ..projected }));
    assert(!interaction_grant_projection(&share, true, Grant { target: " ", ..projected }));
}

}
