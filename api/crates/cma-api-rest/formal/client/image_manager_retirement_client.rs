use cma_api_rest::image_manager_retirement_rules::retired_image_edge_probe;
use vstd::prelude::*;

verus! {

pub fn check_retired_image_edge(query: Option<&str>) {
    let refused = retired_image_edge_probe(query);
    proof {
        reveal_strlit("edge");
    }
    assert(refused <==> query.is_some() && query.unwrap()@ == "edge"@); // checks retired_image_edge_rule with image_manager_retirement_client::check_retired_image_edge in older_web_and_edge_builds_see_the_retired_capability
    let edge = retired_image_edge_probe(Some("edge"));
    let ordinary = retired_image_edge_probe(None);
    assert(edge && !ordinary);
}

}
