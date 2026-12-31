use cma_api_rest::agent_profile_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_profile_manage(observed: Result<(), u8>) {
    let result = profile_manage(observed);
    assert(result <==> observed is Ok); // checks profile_manage_rule with agent_profile_client::check_profile_manage in agent_profile::profile_admission_preserves_owner_and_revision_visibility
    let accepted = profile_manage(Ok::<(),u8>(()));
    let denied = profile_manage(Err::<(),u8>(8));
    assert(accepted && !denied);
}

pub fn check_profile_generated(id: &[u8], prefix: &[u8]) {
    let result = profile_generated_id(id,prefix);
    assert(result <==> id.len() == prefix.len() + 32 && id@.take(prefix.len() as int) == prefix@ && forall|i:int| prefix.len() <= i < id.len() ==> (48 <= #[trigger] id@[i] <= 57 || 97 <= id@[i] <= 102)); // checks profile_generated_id_rule with agent_profile_client::check_profile_generated in agent_profile::profile_admission_preserves_owner_and_revision_visibility
    let zeros = [b'0'; 32];
    let capitals = [b'A'; 32];
    let prefix: [u8; 0] = [];
    proof {
        assert(zeros@.len() == 32);
        assert(capitals@[0] == b'A');
        assert forall|i:int| 0 <= i < 32 implies #[trigger] zeros@[i] == b'0' by {}
        assert(zeros@.take(0) == prefix@);
    }
    let accepted = profile_generated_id(&zeros, &prefix);
    let denied = profile_generated_id(&capitals, &prefix);
    assert(accepted && !denied);
}

pub fn check_profile_revision_id(id: &[u8], prefix: &[u8], reserved: &[u8]) {
    let result = profile_revision_id(id,prefix,reserved);
    assert(id@ == reserved@ ==> result); // checks profile_revision_id_rule with agent_profile_client::check_profile_revision_id in agent_profile::profile_admission_preserves_owner_and_revision_visibility
    assert(result <==> id@ == reserved@ || (id.len() == prefix.len() + 32 && id@.take(prefix.len() as int) == prefix@ && forall|i:int| prefix.len() <= i < id.len() ==> (48 <= #[trigger] id@[i] <= 57 || 97 <= id@[i] <= 102)));
    let accepted = profile_revision_id(&[b'd'], &[b'p'], &[b'd']);
    let denied = profile_revision_id(&[b'x'], &[b'p'], &[b'd']);
    assert(accepted && !denied);
}

pub fn check_agent_profile_owned(owner:&str,caller:&str,internal:bool) {
    let result = agent_profile_owned(owner,caller,internal);
    assert(result <==> owner@ == caller@ && !internal); // checks agent_profile_owned_rule with agent_profile_client::check_agent_profile_owned in agent_profile::profile_admission_preserves_owner_and_revision_visibility
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let accepted = agent_profile_owned("owner","owner",false);
    let denied = agent_profile_owned("owner","other",false);
    let hidden = agent_profile_owned("owner","owner",true);
    assert(accepted && !denied && !hidden);
}

pub fn check_agent_profile_revision(owner:&str,caller:&str,uses:bool,public:bool,retired:bool,internal:bool) {
    let result = agent_profile_revision(owner,caller,uses,public,retired,internal);
    assert(result <==> !internal && (owner@ == caller@ || (uses && public && !retired))); // checks agent_profile_revision_rule with agent_profile_client::check_agent_profile_revision in agent_profile::profile_admission_preserves_owner_and_revision_visibility
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let accepted = agent_profile_revision("owner","other",true,true,false,false);
    let retired = agent_profile_revision("owner","other",true,true,true,false);
    let hidden = agent_profile_revision("owner","owner",true,true,false,true);
    assert(accepted && !retired && !hidden);
}

pub fn check_profile_lookup(observed: Result<Option<u16>, u8>) {
    let result = profile_lookup(observed);
    assert(observed is Ok && observed->Ok_0.is_some() ==> result == Ok(observed->Ok_0.unwrap())); // checks profile_lookup_rule with agent_profile_client::check_profile_lookup in agent_profile::profile_store_and_draft_projections_preserve_exact_values
    assert(observed is Ok && observed->Ok_0.is_none() ==> result == Err(ProfileLookupError::Missing));
    assert(observed is Err ==> result == Err(ProfileLookupError::Store(observed->Err_0)));
    let accepted = profile_lookup(Ok::<Option<u16>,u8>(Some(19)));
    let missing = profile_lookup(Ok::<Option<u16>,u8>(None));
    let error = profile_lookup(Err::<Option<u16>,u8>(7));
    assert(accepted == Ok(19) && missing == Err(ProfileLookupError::Missing) && error == Err(ProfileLookupError::Store(7)));
}

pub fn check_profile_first_revision(items: Vec<u8>) {
    let ghost original = items@;
    let result = profile_first_revision(items);
    assert(original.len() > 0 ==> result == Some(original[0])); // checks profile_first_revision_rule with agent_profile_client::check_profile_first_revision in agent_profile::profile_store_and_draft_projections_preserve_exact_values
    assert(original.len() == 0 ==> result.is_none());
    let mut page = Vec::new();
    page.push(7u8);
    page.push(9u8);
    let first = profile_first_revision(page);
    let empty = profile_first_revision(Vec::<u8>::new());
    assert(first == Some(7) && empty.is_none());
}

pub fn check_profile_view(profile:u8,revision:Result<Option<u16>,u32>) {
    let result = profile_view_parts(profile,revision);
    assert(revision is Ok ==> result == Ok((profile,revision->Ok_0))); // checks profile_view_parts_rule with agent_profile_client::check_profile_view in agent_profile::profile_store_and_draft_projections_preserve_exact_values
    assert(revision is Err ==> result == Err(revision->Err_0));
    let observed = profile_view_parts(5u8,Ok::<_,u32>(Some(17u16)));
    let refused = profile_view_parts(5u8,Err::<Option<u16>,u32>(55));
    assert(observed == Ok((5,Some(17))) && refused == Err(55));
}

pub fn check_profile_draft(version:u64,name:Option<u8>,description:Option<u8>,old_name:u8,old_description:u8) {
    let result = profile_draft(version,name,description,old_name,old_description);
    assert(result.is_some() && description.is_none() ==> result.unwrap().2 == old_description); // checks profile_draft_rule with agent_profile_client::check_profile_draft in agent_profile::profile_store_and_draft_projections_preserve_exact_values
    assert(result.is_some() <==> version < u64::MAX);
    assert(result.is_some() ==> result.unwrap().0 as int == version as int + 1);
    assert(result.is_some() && name.is_none() ==> result.unwrap().1 == old_name);
    assert(result.is_some() && name.is_some() ==> result.unwrap().1 == name.unwrap());
    assert(result.is_some() && description.is_some() ==> result.unwrap().2 == description.unwrap());
    let retained = profile_draft(1,None,Some(9u8),5u8,7u8);
    let overflow = profile_draft(u64::MAX,Some(3u8),None,5u8,7u8);
    assert(retained == Some((2,5,9)) && overflow.is_none());
}

pub fn check_profile_query(query:Result<u8,u16>) {
    let result = profile_query(query);
    assert(query is Ok ==> result == Some(query->Ok_0)); // checks profile_query_rule with agent_profile_client::check_profile_query in agent_profile::profile_store_and_draft_projections_preserve_exact_values
    assert(query is Err ==> result.is_none());
    let accepted = profile_query(Ok::<u8,u16>(8));
    let refused = profile_query(Err::<u8,u16>(422));
    assert(accepted == Some(8) && refused.is_none());
}

}
