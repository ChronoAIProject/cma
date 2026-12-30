verus! {

pub open spec fn prior_reach_grants<'a, T>(
    grants: Seq<RetainedGrant<'a, T>>,
    generation: u64,
) -> Seq<&'a [T]>
    decreases grants.len(),
{
    if grants.len() == 0 {
        Seq::empty()
    } else {
        let prefix = prior_reach_grants(grants.drop_last(), generation);
        let grant = grants.last();
        if grant.floor < generation {
            prefix.push(grant.services)
        } else {
            prefix
        }
    }
}

pub open spec fn retained_reach_groups_rule<'a, T>(
    original: &'a [T],
    grants: &[RetainedGrant<'a, T>],
    generation: u64,
    result: Vec<&'a [T]>,
) -> bool {
    result@ == seq![original] + prior_reach_grants(grants@, generation)
}

}
