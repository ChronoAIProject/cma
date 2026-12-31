use cma_api_rest::marketplace_profile_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_market_admission(observed: Result<bool,u8>) {
    let result = market_admission(observed);
    assert(result == MarketAdmission::Allowed <==> observed == Ok(true)); // checks market_admission_rule with marketplace_profile_client::check_market_admission in marketplace_profile::marketplace_admission_and_fork_preserve_refusals
    assert(result == MarketAdmission::Disabled <==> observed == Ok(false));
    assert(result == MarketAdmission::StoreUnavailable <==> observed is Err);
    let enabled = market_admission(Ok::<bool,u8>(true));
    let disabled = market_admission(Ok::<bool,u8>(false));
    let missing = market_admission(Err::<bool,u8>(9));
    assert(enabled == MarketAdmission::Allowed && disabled == MarketAdmission::Disabled && missing == MarketAdmission::StoreUnavailable);
}

pub fn check_market_kind(value:&str) {
    let result = market_kind(value);
    assert(result == Some(MarketProfileKind::Agent) <==> value@ == "agent-profiles"@); // checks market_kind_rule with marketplace_profile_client::check_market_kind in marketplace_profile::marketplace_kind_and_locator_preserve_exact_identifiers
    assert(result == Some(MarketProfileKind::Workspace) <==> value@ == "workspace-profiles"@);
    assert(result == Some(MarketProfileKind::Sandbox) <==> value@ == "sandbox-profiles"@);
    proof { reveal_strlit("agent-profiles"); reveal_strlit("workspace-profiles"); reveal_strlit("sandbox-profiles"); reveal_strlit("Agent-Profiles"); }
    let agent = market_kind("agent-profiles");
    let refused = market_kind("Agent-Profiles");
    assert(agent == Some(MarketProfileKind::Agent) && refused.is_none());
}

pub fn check_market_locator(value:&str,id:&[u8],agent:&[u8],workspace:&[u8],sandbox:&[u8]) {
    let result = market_locator(value,id,agent,workspace,sandbox);
    assert(value@ == "agent-profiles"@ && id@ == agent@ ==> result == Some(MarketProfileKind::Agent)); // checks market_locator_rule with marketplace_profile_client::check_market_locator in marketplace_profile::marketplace_kind_and_locator_preserve_exact_identifiers
    assert(result == Some(MarketProfileKind::Agent) ==> value@ == "agent-profiles"@);
    assert(result == Some(MarketProfileKind::Workspace) ==> value@ == "workspace-profiles"@);
    assert(result == Some(MarketProfileKind::Sandbox) ==> value@ == "sandbox-profiles"@);
    proof { reveal_strlit("agent-profiles"); reveal_strlit("workspace-profiles"); reveal_strlit("sandbox-profiles"); }
    let agent: &[u8] = &[b'a'];
    let workspace: &[u8] = &[b'w'];
    let sandbox: &[u8] = &[b's'];
    let accepted = market_locator("agent-profiles", agent, agent, workspace, sandbox);
    let unsupported_name = "Agent-Profiles";
    proof {
        reveal_strlit("Agent-Profiles");
        assert(unsupported_name@[0] != "agent-profiles"@[0]);
        assert(unsupported_name@[0] != "workspace-profiles"@[0]);
        assert(unsupported_name@[0] != "sandbox-profiles"@[0]);
    }
    let unsupported = market_locator(unsupported_name, agent, agent, workspace, sandbox);
    assert(accepted == Some(MarketProfileKind::Agent));
    assert(unsupported.is_none());
}

pub fn check_market_limit(requested:Option<u16>) {
    let result = market_limit(requested);
    assert(requested.is_some() && 1 <= requested.unwrap() <= 50 ==> result == requested); // checks market_limit_rule with marketplace_profile_client::check_market_limit in marketplace_profile::marketplace_admission_and_fork_preserve_refusals
    assert(requested.is_none() ==> result == Some(50));
    assert(requested.is_some() && (requested.unwrap() == 0 || requested.unwrap() > 50) ==> result.is_none());
    let accepted = market_limit(Some(50));
    let refused = market_limit(Some(51));
    assert(accepted == Some(50) && refused.is_none());
}

pub fn check_market_fork(requested:Option<u32>) {
    let result = market_fork(requested);
    assert(requested.is_some() && requested.unwrap() > 0 ==> result == ForkRevision::Exact(requested.unwrap())); // checks market_fork_rule with marketplace_profile_client::check_market_fork in marketplace_profile::marketplace_admission_and_fork_preserve_refusals
    assert(requested == Some(0) ==> result == ForkRevision::Refuse);
    assert(requested.is_none() ==> result == ForkRevision::Latest);
    let exact = market_fork(Some(8));
    let refused = market_fork(Some(0));
    let latest = market_fork(None);
    assert(exact == ForkRevision::Exact(8) && refused == ForkRevision::Refuse && latest == ForkRevision::Latest);
}

pub fn check_market_trust(owner:&str,consumer:&str,commands:usize,environment:usize,nested:&[(&str,Option<usize>)]) {
    let result = market_trust(owner,consumer,commands,environment,nested);
    assert(result <==> (owner@ != consumer@ && (commands > 0 || environment > 0)) || (exists|i:int| 0 <= i < nested.len() && (#[trigger] nested@[i]).0@ != consumer@ && nested@[i].1.is_some() && nested@[i].1.unwrap() > 0)); // checks market_trust_rule with marketplace_profile_client::check_market_trust in marketplace_profile::marketplace_trust_and_reference_order_preserve_exact_scope
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let empty: [(&str,Option<usize>);0] = [];
    let foreign = market_trust("owner","other",0,1,&empty);
    let own = market_trust("owner","owner",1,1,&empty);
    assert(foreign && !own);
}

pub fn check_profile_reference(references:&[(&[u8],u32)],prefix:&[u8],reserved:&[u8]) {
    let result = profile_first_invalid_reference(references,prefix,reserved);
    assert(result.is_some() ==> result.unwrap() < references.len() && (references@[result.unwrap() as int].1 == 0 || references@[result.unwrap() as int].0@ != reserved@)); // checks profile_reference_rule with marketplace_profile_client::check_profile_reference in marketplace_profile::marketplace_trust_and_reference_order_preserve_exact_scope
    assert(forall|i:int| 0 <= i < references.len() && (#[trigger] references@[i]).1 == 0 ==> result.is_some() && result.unwrap() <= i);
    let reserved: &[u8] = &[b'a'];
    let prefix: &[u8] = &[b'p'];
    let good = profile_first_invalid_reference(&[(reserved,1)],prefix,reserved);
    let bad = profile_first_invalid_reference(&[(reserved,1),(reserved,0),(reserved,0)],prefix,reserved);
    assert(good.is_none() && bad == Some(1));
}

pub fn check_reference_path(field:&str,index:Option<usize>) {
    let result = reference_path(field,index);
    assert(index.is_some() ==> result == ReferencePath::Indexed(field,index.unwrap())); // checks reference_path_rule with marketplace_profile_client::check_reference_path in marketplace_profile::marketplace_trust_and_reference_order_preserve_exact_scope
    assert(index.is_none() ==> result == ReferencePath::Field(field));
    let field = "content.agent_profiles";
    let indexed = reference_path(field,Some(3));
    let whole = reference_path(field,None);
    assert(indexed == ReferencePath::Indexed(field,3) && whole == ReferencePath::Field(field));
}

}
