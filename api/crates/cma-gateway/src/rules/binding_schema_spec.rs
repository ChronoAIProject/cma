verus! {

pub open spec fn legacy_binding_index_rule(
    collection: &str,
    name: Option<&str>,
    legacy_name: &str,
    key: Option<(usize, i32)>,
    result: bool,
) -> bool {
    let recognized_name = match name { Some(name) => name@ == legacy_name@, None => false };
    result <==> collection@ == "binding_conversations"@ && (recognized_name || key == Some((1, 1)))
}

pub open spec fn binding_index_action_rule(
    observed: BindingIndexObservation,
    unique: bool,
    name: Option<&str>,
    result: BindingIndexAction,
) -> bool {
    match result {
        BindingIndexAction::Observe(value) => observed is Present && value == name,
        BindingIndexAction::MissingUnique => observed is Missing && unique,
        BindingIndexAction::MissingQuery => observed is Missing && !unique,
        BindingIndexAction::Mismatch => observed is Drift,
    }
}

}
