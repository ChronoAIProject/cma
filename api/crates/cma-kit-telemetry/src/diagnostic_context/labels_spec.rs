verus! {
pub open spec fn default_label_rule(labels: Labels<'_>) -> bool {
    &&& labels.0@ == "none"@ && labels.1@ == "none"@
    &&& labels.2@ == "unattributed"@ && labels.3@ == "unspecified"@
}

pub open spec fn scoped_context_rule<T, E>(current: Result<T, E>, selected: Option<T>) -> bool {
    &&& selected.is_some() == current.is_ok()
    &&& selected.is_some() ==> selected->Some_0 == current->Ok_0
}

pub open spec fn registered_method(method: Seq<char>) -> bool {
    set!["GET"@, "POST"@, "PUT"@, "PATCH"@, "DELETE"@, "HEAD"@, "OPTIONS"@].contains(method)
}

pub open spec fn request_label_rule(method: &str, template: Option<&str>, labels: Labels<'_>) -> bool {
    &&& labels.0@ == (if registered_method(method@) { method@ } else { "OTHER"@ })
    &&& labels.1@ == (if template.is_some() { template->Some_0@ } else { "unmatched"@ })
    &&& labels.2@ == "request"@ && labels.3@ == "request"@
}
}
