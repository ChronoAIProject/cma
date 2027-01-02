//! Service guidance for an initial request and a stored access refusal.
use crate::person_access::{AfterFetch, Operation};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("consent_guidance_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefusalStep {
    TakeRefusal,
    ReadNames,
    Base,
    Named,
}

// Rule — Consume guidance before a pending refusal and read the names once. Preserve the base link only for an empty set.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures refusal_step_rule(guidance, count, result)
))]
pub fn refusal_step(guidance: bool, count: Option<usize>) -> RefusalStep {
    if !guidance {
        return RefusalStep::TakeRefusal;
    }
    match count {
        None => RefusalStep::ReadNames,
        Some(0) => RefusalStep::Base,
        Some(_) => RefusalStep::Named,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Destination {
    pub https: bool,
    pub host: bool,
    pub username: bool,
    pub password: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Names {
    pub count: usize,
    pub blank: bool,
    pub control: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LinkRequest {
    Receipt {
        current: bool,
        missing: bool,
    },
    Services {
        names: Names,
        increasing: bool,
    },
    Length {
        bytes: usize,
        stored_names: Option<usize>,
    },
    Text {
        stored: bool,
        control: bool,
        whitespace: bool,
    },
    Provider,
    Application {
        client: bool,
    },
    Named {
        names: Names,
    },
    Stored {
        count: usize,
        path: bool,
        fragment: bool,
        ordered: bool,
        apps: usize,
        pairs: usize,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LinkAction {
    ReadNames,
    ReadLink,
    CheckText,
    Parse,
    Discard,
    NamesOnly,
    Use,
    Build,
    ReplaceServices,
}

// Rule — Read stored names before the link and check the text before parsing. Keep usable names even when the HTTPS link does not reproduce them exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures consent_destination_rule(url, request, result)
))]
pub fn consent_destination(url: Option<Destination>, request: LinkRequest) -> LinkAction {
    use LinkAction::*;
    let secure = match url {
        Some(u) => u.https && u.host && !u.username && !u.password,
        None => false,
    };
    match request {
        LinkRequest::Receipt { current, missing } => {
            if current && missing {
                ReadNames
            } else {
                Discard
            }
        }
        LinkRequest::Services { names, increasing } => {
            if names.count > 0 && increasing && !names.blank && !names.control {
                ReadLink
            } else {
                Discard
            }
        }
        LinkRequest::Length {
            bytes,
            stored_names,
        } => match stored_names {
            Some(count) if bytes > 2048 || count > 40 => NamesOnly,
            None if bytes > 2048 => Discard,
            _ => CheckText,
        },
        LinkRequest::Text {
            stored,
            control,
            whitespace,
        } => {
            if stored && control {
                NamesOnly
            } else if !stored && (control || whitespace) {
                Discard
            } else {
                Parse
            }
        }
        LinkRequest::Stored {
            count,
            path,
            fragment,
            ordered,
            apps,
            pairs,
        } => {
            if secure
                && path
                && !fragment
                && ordered
                && apps == 1
                && pairs > 0
                && pairs - 1 == count
            {
                Use
            } else {
                NamesOnly
            }
        }
        LinkRequest::Provider if secure => Use,
        LinkRequest::Application { client: true } if secure => Build,
        LinkRequest::Named { names }
            if secure && names.count > 0 && names.count <= 40 && !names.blank && !names.control =>
        {
            ReplaceServices
        }
        _ => Discard,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum QueryField {
    Service,
    Application,
    Other,
}

// Rule — Replace only service parameters and count only nonempty app parameters on a stored link.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures consent_parameter_rule(key, value, result)
))]
pub fn consent_parameter(key: &str, value: &str) -> QueryField {
    if key == "service" {
        QueryField::Service
    } else if key == "app" && !value.is_empty() {
        QueryField::Application
    } else {
        QueryField::Other
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Guidance {
    Initial {
        operation: Operation,
        action: AfterFetch,
    },
    Restricted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instruction {
    AgreeAndCreate,
    Create,
    AgreeAndSend,
    Send,
    AgreeAndRepeat,
    ReviewAndRepeat,
    TickLink,
    TickManually,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Instructions {
    pub action: Instruction,
    pub list_names: bool,
}

// Rule — A person makes the initial call once. Other callers repeat after consent. List names for restricted access or when an initial link cannot carry them.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures consent_instructions_rule(reason, linked, named, result)
))]
pub fn consent_instructions(reason: Guidance, linked: bool, named: bool) -> Instructions {
    use Instruction::*;
    let list_names = !linked && named;
    let action = match reason {
        Guidance::Restricted => {
            return Instructions {
                action: if linked { TickLink } else { TickManually },
                list_names: true,
            }
        }
        Guidance::Initial {
            operation,
            action: AfterFetch::NeedPerson,
        } => match (operation, linked) {
            (Operation::Create, true) => AgreeAndCreate,
            (Operation::Create, false) => Create,
            (_, true) => AgreeAndSend,
            (_, false) => Send,
        },
        Guidance::Initial {
            action: AfterFetch::AskConsent,
            ..
        } if list_names => ReviewAndRepeat,
        Guidance::Initial { .. } => AgreeAndRepeat,
    };
    Instructions { action, list_names }
}
