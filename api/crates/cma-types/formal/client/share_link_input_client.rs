verus! {

pub fn check_share_link_audience_inputs(audience: &AgentShareAudience) {
    let actual = share_link_audience_inputs(audience);
    assert(match (audience, actual) { // checks share_link_audience_selection with check_share_link_audience_inputs in checks::access::shares::bounded_link_inputs::first_excess_recipient_refuses_share_link
        (AgentShareAudience::Public, AudienceInputs::Public) => true,
        (
            AgentShareAudience::Organization { organization_id },
            AudienceInputs::Organization(id),
        ) => id.0@ == organization_id.0@,
        (AgentShareAudience::Users { subjects }, AudienceInputs::Users(ids)) => {
            let provided = subjects@;
            let selected = ids@;
            &&& selected.len() <= 101
            &&& selected.len() <= provided.len()
            &&& (provided.len() <= 101 ==> selected.len() == provided.len())
            &&& (provided.len() >= 101 ==> selected.len() == 101)
            &&& forall |i: int| 0 <= i < selected.len() ==> (#[trigger] selected[i]) == provided[i]
        },
        _ => false,
    });
}

pub fn check_share_link_accepted_inputs(link: &AgentShareLink) {
    let actual = share_link_accepted_inputs(link);
    let ghost provided = link.accepted_subjects@;
    let ghost selected = actual@;
    assert(selected.len() <= 1001 // checks share_link_accepted_selection with check_share_link_accepted_inputs in checks::access::shares::bounded_link_inputs::first_excess_recipient_refuses_share_link
        && selected.len() <= provided.len()
        && (provided.len() <= 1001 ==> selected.len() == provided.len())
        && (provided.len() >= 1001 ==> selected.len() == 1001)
        && (forall |i: int| 0 <= i < selected.len() ==> (#[trigger] selected[i]) == provided[i]));
}

// These facts constrain the specification independently of the function guarantees.
pub proof fn share_link_literal_audience_bounds(audience: &AgentShareAudience, ids: &[SubjectId]) {
    if let AgentShareAudience::Users { subjects } = audience {
        let names = subjects@;
        let matches = share_link_audience_selection(audience, AudienceInputs::Users(ids));
        assert(names.len() == 100 ==> matches == (ids@ == names.take(100)));
        assert(names.len() == 101 ==> matches == (ids@ == names.take(101)));
        assert(names.len() == 102 ==> matches == (ids@ == names.take(101)));
        if matches && names.len() == 102 {
            assert(ids@.len() == 101 && ids@[100] == names[100]);
        }
    }
}

pub proof fn share_link_literal_accepted_bounds(link: &AgentShareLink, ids: &[SubjectId]) {
    let accepted = link.accepted_subjects@;
    let matches = share_link_accepted_selection(link, ids);
    assert(accepted.len() == 1000 ==> matches == (ids@ == accepted.take(1000)));
    assert(accepted.len() == 1001 ==> matches == (ids@ == accepted.take(1001)));
    assert(accepted.len() == 1002 ==> matches == (ids@ == accepted.take(1001)));
    if matches && accepted.len() == 1002 {
        assert(ids@.len() == 1001 && ids@[1000] == accepted[1000]);
    }
}

}
