//! Admission and result rules for the retained measured repair command.
use crate::completeness_contract::{text, whitespace};
use crate::measured_replay_rules::measured_replay_decimal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_repair_cli_rules_spec.rs");
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredRepairArguments<'a> {
    pub source: &'a str,
    pub minute: &'a str,
    pub evidence: &'a str,
    pub predecessor: &'a str,
    pub apply: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MeasuredRepairCommand<'a> {
    Ignore,
    Refused(&'static str),
    Repair(MeasuredRepairArguments<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(command =>
    ensures measured_repair_command_rule(arguments@, command)
))]
pub fn measured_repair_command<'a>(arguments: &[&'a str]) -> MeasuredRepairCommand<'a> {
    if arguments.is_empty() || arguments[0] != "--repair-measured-usage" {
        return MeasuredRepairCommand::Ignore;
    }
    if arguments.len() != 6 {
        return MeasuredRepairCommand::Refused("usage: --repair-measured-usage SOURCE_STREAM MINUTE_SECONDS EVIDENCE_DIGEST PREDECESSOR_EVENT --dry-run|--apply");
    }
    let apply = arguments[5] == "--apply";
    if !apply && arguments[5] != "--dry-run" {
        return MeasuredRepairCommand::Refused("explicit repair mode required");
    }
    MeasuredRepairCommand::Repair(MeasuredRepairArguments {
        source: arguments[1],
        minute: arguments[2],
        evidence: arguments[3],
        predecessor: arguments[4],
        apply,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(minute =>
    ensures measured_repair_minute_argument_rule(bytes@, minute)
))]
pub fn measured_repair_minute_argument(bytes: &[u8]) -> Option<u64> {
    let minute = measured_replay_decimal(bytes)?;
    if minute > u64::MAX as u128 {
        return None;
    }
    Some(minute as u64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_repair_database_name_rule(name, accepted)
))]
pub fn measured_repair_database_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    let mut chars = name.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == name.spec_bytes(), 0 < bytes.len() <= 63,
            0 <= remaining(&chars).len() <= name@.len(),
            remaining(&chars) == name@.skip(name@.len() - remaining(&chars).len()),
            forall |i: int| 0 <= i < name@.len() - remaining(&chars).len()
                ==> !measured_repair_database_reserved(#[trigger] name@[i]),
            vstd::std_specs::iter::IteratorSpec::decrease(&chars) is Some,
        decreases remaining(&chars).len(),
    ))]
    loop {
        let Some(character) = chars.next() else {
            return true;
        };
        if whitespace(character) || matches!(character, '/' | '\\' | '.' | '"' | '$' | '\0') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let offset = name@.len() - remaining(&chars).len() - 1;
                assert(name@[offset] == character);
                assert(measured_repair_database_reserved(name@[offset]));
            }
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures measured_repair_producer_rule(namespace, issuer, admitted)
))]
pub fn measured_repair_producer(namespace: &str, issuer: &str) -> bool {
    text(namespace) && text(issuer)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredRepairReport {
    pub complete: bool,
    pub dry_run: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(report =>
    ensures measured_repair_report_rule(work, apply, report)
))]
pub fn measured_repair_report<E>(
    work: Option<Result<bool, E>>,
    apply: bool,
) -> Result<MeasuredRepairReport, &'static str> {
    match work {
        None => Err("repair outcome uncertain; retry the same request"),
        Some(Err(_)) => {
            Err("repair refused or incomplete; retain the exact request and inspect evidence")
        }
        Some(Ok(complete)) => Ok(MeasuredRepairReport {
            complete,
            dry_run: !apply,
        }),
    }
}
