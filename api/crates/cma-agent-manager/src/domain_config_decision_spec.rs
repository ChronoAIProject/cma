verus! {

pub open spec fn legal_terms_setting_rule(raw: Option<&str>, selected: Option<&str>) -> bool {
    match selected {
        None => raw is None || raw->0.len() == 0,
        Some(text) => raw is Some && text@ == raw->0@ && raw->0.len() > 0,
    }
}

pub open spec fn task_experience_source_rule(raw: Option<&str>, source: TaskExperienceSource<'_>) -> bool {
    match source {
        TaskExperienceSource::Default => raw is None,
        TaskExperienceSource::Configured { contents } => raw is Some && contents@ == raw->0@,
    }
}

pub open spec fn replica_origin_rule(raw: &str, parts: &OriginParts<'_>, valid: bool) -> bool {
    valid == (raw.len() <= 2_048 && (parts.scheme@ == "http"@ || parts.scheme@ == "https"@)
        && parts.path@ == "/"@ && parts.host_present && parts.username_empty
        && !parts.password_present && !parts.query_present && !parts.fragment_present)
}

pub open spec fn only_two_spaces(raw: Seq<u8>, left: int, right: int) -> bool {
    &&& 0 <= left < right < raw.len()
    &&& forall|i: int| 0 <= i < raw.len() ==> (#[trigger] raw[i] == 32) == (i == left || i == right)
}

pub open spec fn legal_terms_separators_rule(raw: Seq<u8>, separators: Option<(usize, usize)>) -> bool {
    match separators {
        Some((left, right)) => only_two_spaces(raw, left as int, right as int),
        None => !(exists|left: int, right: int|
            #![trigger raw[left], raw[right]]
            only_two_spaces(raw, left, right)),
    }
}
}
