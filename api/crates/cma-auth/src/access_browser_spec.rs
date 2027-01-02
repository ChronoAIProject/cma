verus! {

pub open spec fn browser_step_rule(
    provider: Option<&str>, personal: Option<bool>, claims: Option<BrowserClaims>,
    result: BrowserStep,
) -> bool {
    if provider.is_none() || (personal.is_some() && !personal.unwrap()) {
        result is Profile
    } else if personal.is_none() {
        result is CheckPersonal
    } else {
        match claims {
            None => result is ReadClaims,
            Some(BrowserClaims::Unreadable) => result is Profile,
            Some(BrowserClaims::Parsed { token_type, client, no_confirmation, no_key, no_forwarding }) => {
                let eligible = client.is_some() && client.unwrap()@ =~= provider.unwrap()@
                    && token_type.is_some() && token_type.unwrap()@ =~= "access"@
                    && no_confirmation && no_key && no_forwarding;
                &&& result is Ordinary <==> eligible
                &&& result is Profile <==> !eligible
            }
        }
    }
}

}
