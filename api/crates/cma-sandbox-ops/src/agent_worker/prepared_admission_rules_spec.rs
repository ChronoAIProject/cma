verus! {

pub open spec fn prepared_owner_agent_rule(owner: &str, target: &str, result: bool) -> bool {
    (result ==> owner@ == target@) && (owner@ == target@ ==> result)
}

pub open spec fn prepared_attachment_deferred_rule(managed: bool, settings: bool, result: bool) -> bool {
    (managed ==> result) && (settings ==> result) && (result ==> managed || settings)
}

}
