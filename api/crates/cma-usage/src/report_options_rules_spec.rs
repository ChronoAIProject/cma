use crate::report_validation::blank_rule;

verus! {

pub open spec fn owner_options_source_rule(
    directory: bool, search: &str, result: OwnerOptionsSource,
) -> bool {
    let uses_directory_authority =
        result is DirectorySearch || result is DirectoryAndRetainedIds;
    let filters_display_name = result is DirectorySearch || result is RetainedSearch;
    uses_directory_authority == directory && filters_display_name == !blank_rule(search@)
}

pub open spec fn options_range_rule(
    selected: Option<&str>, after: Option<&str>, result: OptionsRange<'_>,
) -> bool {
    match result {
        OptionsRange::Selected(value) => selected == Some(value),
        OptionsRange::After(value) => selected.is_none() && after == Some(value),
        OptionsRange::All => selected.is_none() && after.is_none(),
    }
}

pub open spec fn options_access_rule(admin: bool, result: Result<(), MetricsError>) -> bool {
    (result is Ok && admin) || (result matches Err(MetricsError::Forbidden) && !admin)
}

pub open spec fn options_cursor_rule(
    count: usize, limit: u16, result: Result<Option<usize>, MetricsError>,
) -> bool {
    match result {
        Ok(None) => count <= limit as int,
        Ok(Some(index)) => count > limit as int && index as int + 2 == count as int,
        Err(MetricsError::Unavailable) => count > limit as int && count < 2,
        Err(_) => false,
    }
}

pub open spec fn options_regex_escape_rule(character: char, escaped: bool) -> bool {
    escaped <==> set!['.', '+', '*', '?', '(', ')', '|', '[', ']', '{', '}', '^', '$', '\\'].contains(character)
}

pub open spec fn options_page_size_rule(limit: u16, requested: u32) -> bool {
    requested as int == limit as int + 1
}


pub open spec fn options_read_rule(
    kind: DiscoveryKind, directory: bool, owner: Option<&str>,
    search: &str, result: &OptionsRead<'_>,
) -> bool {
    let requested_name = if blank_rule(search@) { None } else { Some(search) };
    match result {
        OptionsRead::Owner(source) => kind is Owner
            && owner_options_source_rule(directory, search, *source),
        OptionsRead::Sandbox { owner: scoped_owner, search: name } =>
            kind is Sandbox && *scoped_owner == owner && *name == requested_name,
        OptionsRead::Runtime { search: name } => kind is Runtime && *name == requested_name,
    }
}
}
