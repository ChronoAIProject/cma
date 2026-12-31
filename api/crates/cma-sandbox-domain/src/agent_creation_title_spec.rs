verus! {

pub open spec fn creation_title_rule(
    name: &str,
    cleaned: Option<&str>,
    valid: bool,
    owner_named: bool,
    revision: u64,
    result: Option<(&str, Option<&str>)>,
) -> bool {
    match cleaned {
        None => result.is_none(),
        Some(title) => {
            let allowed = valid && name@.len() > 0 && title@.len() > 0 && revision == 0
                && (owner_named || name@ == title@);
            &&& result.is_some() == allowed
            &&& allowed ==> result.unwrap().0 == title
            &&& allowed ==> result.unwrap().1 == (if name@ == title@ { None } else { Some(name) })
        }
    }
}

}
