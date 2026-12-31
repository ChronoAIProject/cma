verus! {

pub open spec fn market_admission_rule<E>(observed: Result<bool,E>, result: MarketAdmission) -> bool {
    &&& (result == MarketAdmission::Allowed <==> observed == Ok(true))
    &&& (result == MarketAdmission::Disabled <==> observed == Ok(false))
    &&& (result == MarketAdmission::StoreUnavailable <==> observed is Err)
}

pub open spec fn market_kind_rule(value: &str, result: Option<MarketProfileKind>) -> bool {
    &&& (result == Some(MarketProfileKind::Agent) <==> value@ == "agent-profiles"@)
    &&& (result == Some(MarketProfileKind::Workspace) <==> value@ == "workspace-profiles"@)
    &&& (result == Some(MarketProfileKind::Sandbox) <==> value@ == "sandbox-profiles"@)
    &&& (result.is_none() <==> value@ != "agent-profiles"@ && value@ != "workspace-profiles"@ && value@ != "sandbox-profiles"@)
}

pub open spec fn market_locator_rule(
    value: &str, id: Seq<u8>, agent: Seq<u8>, workspace: Seq<u8>, sandbox: Seq<u8>,
    result: Option<MarketProfileKind>,
) -> bool {
    &&& (result == Some(MarketProfileKind::Agent) <==> value@ == "agent-profiles"@ &&
        (id == agent || crate::agent_profile_rules::generated_profile_id(id, seq![b'a',b'g',b'p',b'_'])))
    &&& (result == Some(MarketProfileKind::Workspace) <==> value@ == "workspace-profiles"@ &&
        (id == workspace || crate::agent_profile_rules::generated_profile_id(id, seq![b'w',b'k',b'p',b'_'])))
    &&& (result == Some(MarketProfileKind::Sandbox) <==> value@ == "sandbox-profiles"@ &&
        (id == sandbox || crate::agent_profile_rules::generated_profile_id(id, seq![b's',b'b',b'p',b'_'])))
    &&& (value@ != "agent-profiles"@ && value@ != "workspace-profiles"@ && value@ != "sandbox-profiles"@ ==> result.is_none())
}

pub open spec fn market_limit_rule(requested: Option<u16>, result: Option<u16>) -> bool {
    &&& (requested.is_none() ==> result == Some(50))
    &&& (requested.is_some() && 1 <= requested.unwrap() <= 50 ==> result == requested)
    &&& (requested.is_some() && (requested.unwrap() == 0 || requested.unwrap() > 50) ==> result.is_none())
}

pub open spec fn market_fork_rule(requested: Option<u32>, result: ForkRevision) -> bool {
    &&& (result == ForkRevision::Latest <==> requested.is_none())
    &&& (result == ForkRevision::Refuse <==> requested == Some(0))
    &&& (requested.is_some() && requested.unwrap() > 0 ==> result == ForkRevision::Exact(requested.unwrap()))
}

pub open spec fn foreign_workspace_commands(item: (&str,Option<usize>), consumer: &str) -> bool {
    item.0@ != consumer@ && item.1.is_some() && item.1.unwrap() > 0
}

pub open spec fn market_trust_rule(
    owner: &str, consumer: &str, commands: usize, environment: usize,
    nested: Seq<(&str,Option<usize>)>, result: bool,
) -> bool {
    result <==> (owner@ != consumer@ && (commands > 0 || environment > 0)) ||
        (exists|i:int| 0 <= i < nested.len() && foreign_workspace_commands(#[trigger] nested[i], consumer))
}

pub open spec fn valid_profile_reference(reference: (&[u8],u32), prefix: Seq<u8>, reserved: Seq<u8>) -> bool {
    reference.1 != 0 && (reference.0@ == reserved || crate::agent_profile_rules::generated_profile_id(reference.0@, prefix))
}

pub open spec fn profile_reference_rule(
    references: Seq<(&[u8],u32)>, prefix: Seq<u8>, reserved: Seq<u8>, result: Option<usize>,
) -> bool {
    &&& (result.is_none() <==> forall|i:int| 0 <= i < references.len() ==> valid_profile_reference(#[trigger] references[i], prefix, reserved))
    &&& (result.is_some() ==> result.unwrap() < references.len() && !valid_profile_reference(references[result.unwrap() as int], prefix, reserved))
    &&& (result.is_some() ==> forall|i:int| 0 <= i < result.unwrap() ==> valid_profile_reference(#[trigger] references[i], prefix, reserved))
}

pub open spec fn reference_path_rule(field: &str, index: Option<usize>, result: ReferencePath<'_>) -> bool {
    &&& (index.is_none() ==> result == ReferencePath::Field(field))
    &&& (index.is_some() ==> result == ReferencePath::Indexed(field, index.unwrap()))
}

}
