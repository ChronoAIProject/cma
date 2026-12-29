use vstd::string::StringSliceAdditionalSpecFns;

verus! {
// An organization label belongs only to an organization audience.
pub open spec fn audience_org(a: &AgentShareAudience, answer: Option<&SubjectId>) -> bool {
    match a {
        AgentShareAudience::Organization { organization_id } => answer == Some(organization_id),
        _ => answer.is_none(),
    }
}

// Only an explicit user list narrows the subject test. Organization checks are separate.
pub open spec fn subject_allowed(a: &AgentShareAudience, who: &SubjectId) -> bool {
    match a {
        AgentShareAudience::Users { subjects } => exists |i: int| 0 <= i < subjects@.len()
            && (#[trigger] subjects@[i]).0@ == who.0@,
        _ => true,
    }
}

// A legacy share names its recipient directly. Link shares use the audience.
pub open spec fn share_org(share: &ResourceShare, answer: Option<&SubjectId>) -> bool {
    match share.link {
        Some(link) => audience_org(&link.audience, answer),
        None => answer == Some(&share.target_org_id),
    }
}
}

verus! {
pub open spec fn listed(ids: Seq<SubjectId>, who: SubjectId) -> bool {
    exists |i: int| 0 <= i < ids.len() && (#[trigger] ids[i]).0@ == who.0@
}

// Recipient matching is independent of structural validity and revocation.
pub open spec fn incoming_recipient(share: &ResourceShare, who: &SubjectId, orgs: &[SubjectId]) -> bool {
    match share.link {
        None => listed(orgs@, share.target_org_id),
        Some(link) => listed(link.accepted_subjects@, *who) && match link.audience {
            AgentShareAudience::Organization { organization_id } => listed(orgs@, organization_id),
            _ => true,
        },
    }
}

pub open spec fn digest_text_valid(digest: &str, accepted: bool) -> bool {
    accepted == super::recipients::digest_rule(digest.spec_bytes())
}
}
