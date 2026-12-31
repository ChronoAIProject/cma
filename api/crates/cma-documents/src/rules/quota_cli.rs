use super::{activation_id, byte_prefix};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quota_cli_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaCliAction<'a> {
    Status,
    Prepare(&'a str),
    Bind {
        activation: &'a str,
        inventory: &'a str,
        namespace: &'a str,
    },
    Install {
        path: &'a str,
        apply: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaCliPlan<'a> {
    pub action: QuotaCliAction<'a>,
    pub dry_run: bool,
}

/// Rule — The first argument alone claims the document quota command prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_cli_requested_result(first, result)))]
pub fn quota_cli_requested(first: Option<&str>) -> bool {
    match first {
        Some(first) => byte_prefix(first.as_bytes(), b"--document-quota-"),
        None => false,
    }
}

/// Rule — Select one explicit operator command and preserve its arguments and dry-run status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_cli_plan_result(arguments@, result)))]
pub fn quota_cli_plan<'a>(arguments: &[&'a str]) -> Result<QuotaCliPlan<'a>, &'static str> {
    let action = match arguments.len() {
        1 if arguments[0] == "--document-quota-status" => QuotaCliAction::Status,
        2 if arguments[0] == "--document-quota-prepare" && activation_id(arguments[1].as_bytes()) => {
            QuotaCliAction::Prepare(arguments[1])
        }
        3 if arguments[0] == "--document-quota-install"
            && (arguments[2] == "--dry-run" || arguments[2] == "--apply") =>
        {
            QuotaCliAction::Install {
                path: arguments[1],
                apply: arguments[2] == "--apply",
            }
        }
        5 if arguments[0] == "--document-quota-bind-storage" && arguments[4] == "--writers-drained" => {
            QuotaCliAction::Bind {
                activation: arguments[1],
                inventory: arguments[2],
                namespace: arguments[3],
            }
        }
        _ => return Err("unsupported document quota command; installation requires explicit --dry-run or --apply"),
    };
    Ok(QuotaCliPlan {
        action,
        dry_run: matches!(action, QuotaCliAction::Install { apply: false, .. }),
    })
}

/// Rule — A quota database name has 1–63 bytes and contains no prohibited scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_cli_database_result(name, result)))]
pub fn quota_cli_database(name: &str) -> Result<(), &'static str> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return Err("invalid database name");
    }
    let mut prohibited = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant quota_cli_name_characters(name@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), prohibited),
        ensures prohibited == quota_cli_name_has_prohibited(name@, name@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in name.chars() {
        prohibited |=
            scalar.is_whitespace() || matches!(scalar, '/' | '\\' | '.' | '"' | '$' | '\0');
    }
    if prohibited {
        return Err("invalid database name");
    }
    Ok(())
}

/// Rule — Require the exact quota collection before any write or status read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_cli_collection_result(collections@, required, result)))]
pub fn quota_cli_collection(collections: &[String], required: &str) -> Result<(), &'static str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= collections@.len(),
            !quota_cli_has_collection(collections@, required, index as int),
        decreases collections@.len() - index
    ))]
    while index < collections.len() {
        if collections[index].as_str() == required {
            return Ok(());
        }
        index += 1;
    }
    Err("deploy compatible readers and initialize the quota collection first")
}
