verus! {

pub open spec fn inventory_child_name_rule(child: Child, result: &str) -> bool {
    result@ == match child {
        Child::RouteList => "route_list"@,
        Child::ClaimRead => "claim_read"@,
        Child::AttachmentRead => "attachment_read"@,
    }
}

}
