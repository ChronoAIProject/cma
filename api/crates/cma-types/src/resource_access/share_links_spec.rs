use vstd::prelude::proof;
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

verus! {
pub open spec fn subject_bytes(id: &SubjectId) -> Seq<u8> {
    vstd::utf8::encode_utf8(id.0@)
}

pub open spec fn clean_subject(id: &SubjectId) -> bool {
    let bytes = subject_bytes(id);
    &&& 1 <= bytes.len() <= 128
    &&& crate::text::no_edge_whitespace(id.0@)
    &&& forall |i: int| 0 <= i < bytes.len() ==> (#[trigger] bytes[i]) >= 32 && bytes[i] != 127
}

pub open spec fn distinct_subjects(ids: Seq<SubjectId>) -> bool {
    forall |i: int, j: int| 0 <= i < j < ids.len() ==>
        subject_bytes(&(#[trigger] ids[i])) != subject_bytes(&(#[trigger] ids[j]))
}

pub open spec fn share_audience_valid(audience: &AgentShareAudience) -> bool {
    match audience {
        AgentShareAudience::Public => true,
        AgentShareAudience::Organization { organization_id } => clean_subject(organization_id),
        AgentShareAudience::Users { subjects } => {
            &&& 1 <= subjects@.len() <= 100
            &&& distinct_subjects(subjects@)
            &&& forall |i: int| 0 <= i < subjects@.len() ==> clean_subject(&(#[trigger] subjects@[i]))
        },
    }
}

pub open spec fn accepted_subject(audience: &AgentShareAudience, id: &SubjectId) -> bool {
    &&& 1 <= subject_bytes(id).len() <= 128
    &&& match audience {
        AgentShareAudience::Users { subjects } => exists |i: int| 0 <= i < subjects@.len()
            && subject_bytes(&(#[trigger] subjects@[i])) == subject_bytes(id),
        _ => true,
    }
}

pub open spec fn share_link_valid(link: &AgentShareLink) -> bool {
    &&& share_audience_valid(&link.audience)
    &&& recipients::digest_rule(vstd::utf8::encode_utf8(link.token_sha256@))
    &&& link.accepted_subjects@.len() <= 1000
    &&& distinct_subjects(link.accepted_subjects@)
    &&& forall |i: int| 0 <= i < link.accepted_subjects@.len() ==>
        accepted_subject(&link.audience, &(#[trigger] link.accepted_subjects@[i]))
}

pub open spec fn id_projection(id: &SubjectId, facts: IdFacts) -> bool {
    &&& facts.bytes@ == subject_bytes(id)
    &&& facts.trimmed <= facts.bytes@.len()
    &&& (facts.trimmed == facts.bytes@.len()) == crate::text::no_edge_whitespace(id.0@)
    &&& exists |low: int, high: int| #[trigger] crate::text::trim_range(id.0@, low, high)
        && facts.trimmed == vstd::utf8::encode_utf8(id.0@.subrange(low, high)).len()
}

pub open spec fn projected_ids(ids: Seq<SubjectId>, facts: Seq<IdFacts>) -> bool {
    &&& facts.len() == ids.len()
    &&& forall |i: int| 0 <= i < facts.len() ==> id_projection(&ids[i], #[trigger] facts[i])
}

pub open spec fn audience_facts_projection(audience: &AgentShareAudience, kind: Audience, facts: Seq<IdFacts>) -> bool {
    match audience {
        AgentShareAudience::Public => kind is Public && facts.len() == 0,
        AgentShareAudience::Organization { organization_id } =>
            kind is Organization && facts.len() == 1 && id_projection(organization_id, facts[0]),
        AgentShareAudience::Users { subjects } => kind is Users
            && projected_ids(subjects@.take(if subjects@.len() <= 100 { subjects@.len() as int } else { 101 }), facts),
    }
}
}
