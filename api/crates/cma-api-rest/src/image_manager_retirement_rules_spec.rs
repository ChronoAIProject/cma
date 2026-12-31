verus! {

pub open spec fn retired_image_edge_rule(query: Option<&str>, refused: bool) -> bool {
    refused <==> query.is_some() && query.unwrap()@ == "edge"@
}

}
