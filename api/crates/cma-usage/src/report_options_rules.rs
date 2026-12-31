use crate::{report_validation::blank_text, sandbox_metrics::MetricsError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_options_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerOptionsSource {
    DirectorySearch,
    RetainedSearch,
    RetainedIds,
    DirectoryAndRetainedIds,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    owner_options_source_rule(directory, search, result)
))]
pub fn owner_options_source(directory: bool, search: &str) -> OwnerOptionsSource {
    match (directory, blank_text(search)) {
        (true, false) => OwnerOptionsSource::DirectorySearch,
        (false, false) => OwnerOptionsSource::RetainedSearch,
        (false, true) => OwnerOptionsSource::RetainedIds,
        (true, true) => OwnerOptionsSource::DirectoryAndRetainedIds,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OptionsRange<'a> {
    Selected(&'a str),
    After(&'a str),
    All,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_range_rule(selected, after, result)
))]
pub fn options_range<'a>(selected: Option<&'a str>, after: Option<&'a str>) -> OptionsRange<'a> {
    if let Some(value) = selected {
        OptionsRange::Selected(value)
    } else if let Some(value) = after {
        OptionsRange::After(value)
    } else {
        OptionsRange::All
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_access_rule(admin, result)
))]
pub fn options_access(admin: bool) -> Result<(), MetricsError> {
    if admin {
        Ok(())
    } else {
        Err(MetricsError::Forbidden)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_cursor_rule(count, limit, result)
))]
pub fn options_cursor(count: usize, limit: u16) -> Result<Option<usize>, MetricsError> {
    if count <= limit as usize {
        return Ok(None);
    }
    let last = count.checked_sub(2).ok_or(MetricsError::Unavailable)?;
    Ok(Some(last))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_regex_escape_rule(character, result)
))]
pub fn options_regex_escape(character: char) -> bool {
    matches!(
        character,
        '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' | '\\'
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_page_size_rule(limit, result)
))]
pub fn options_page_size(limit: u16) -> u32 {
    limit as u32 + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiscoveryKind {
    Owner,
    Sandbox,
    Runtime,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OptionsRead<'a> {
    Owner(OwnerOptionsSource),
    Sandbox {
        owner: Option<&'a str>,
        search: Option<&'a str>,
    },
    Runtime {
        search: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    options_read_rule(kind, directory, owner, search, &result)
))]
pub fn options_read<'a>(
    kind: DiscoveryKind,
    directory: bool,
    owner: Option<&'a str>,
    search: &'a str,
) -> OptionsRead<'a> {
    match kind {
        DiscoveryKind::Owner => OptionsRead::Owner(owner_options_source(directory, search)),
        DiscoveryKind::Sandbox => OptionsRead::Sandbox {
            owner,
            search: if blank_text(search) {
                None
            } else {
                Some(search)
            },
        },
        DiscoveryKind::Runtime => OptionsRead::Runtime {
            search: if blank_text(search) {
                None
            } else {
                Some(search)
            },
        },
    }
}
