verus! {

pub open spec fn share_link_audience_selection(
    audience: &AgentShareAudience,
    selected: AudienceInputs<'_>,
) -> bool {
    match (audience, selected) {
        (AgentShareAudience::Public, AudienceInputs::Public) => true,
        (
            AgentShareAudience::Organization { organization_id },
            AudienceInputs::Organization(id),
        ) => id == organization_id,
        (AgentShareAudience::Users { subjects }, AudienceInputs::Users(ids)) => {
            let count = subjects@.len();
            let end = if count <= 100 { count as int } else { 101 };
            &&& ids@.len() == end
            &&& ids@ == subjects@.subrange(0, end)
        },
        _ => false,
    }
}

pub open spec fn share_link_accepted_selection(link: &AgentShareLink, ids: &[SubjectId]) -> bool {
    let subjects = link.accepted_subjects@;
    let end = if subjects.len() <= 1000 { subjects.len() as int } else { 1001 };
    &&& ids@.len() == end
    &&& ids@ == subjects.subrange(0, end)
}

}
