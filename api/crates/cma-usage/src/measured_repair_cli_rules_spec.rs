verus! {

use crate::completeness_contract::{remaining, text_valid, unicode_whitespace};
use crate::measured_replay_rules::measured_replay_decimal_rule;
use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn measured_repair_command_rule(arguments: Seq<&str>, command: MeasuredRepairCommand<'_>) -> bool {
    let targeted = arguments.len() > 0 && arguments[0]@ == "--repair-measured-usage"@;
    let apply = arguments[5]@ == "--apply"@;
    let preview = arguments[5]@ == "--dry-run"@;
    match command {
        MeasuredRepairCommand::Ignore => !targeted,
        MeasuredRepairCommand::Refused(reason) => targeted && (
            if arguments.len() != 6 {
                reason == "usage: --repair-measured-usage SOURCE_STREAM MINUTE_SECONDS EVIDENCE_DIGEST PREDECESSOR_EVENT --dry-run|--apply"
            } else {
                !apply && !preview && reason == "explicit repair mode required"
            }
        ),
        MeasuredRepairCommand::Repair(parsed) => targeted && arguments.len() == 6 && (apply || preview)
            && (parsed.source, parsed.minute, parsed.evidence, parsed.predecessor, parsed.apply)
                == (arguments[1], arguments[2], arguments[3], arguments[4], apply),
    }
}

pub open spec fn measured_repair_minute_argument_rule(bytes: Seq<u8>, minute: Option<u64>) -> bool {
    match minute {
        Some(minute) => measured_replay_decimal_rule(bytes, Some(minute as u128)),
        None => measured_replay_decimal_rule(bytes, None)
            || exists |value: u128| value > u64::MAX && #[trigger] measured_replay_decimal_rule(bytes, Some(value)),
    }
}

pub open spec fn measured_repair_database_reserved(character: char) -> bool {
    unicode_whitespace(character) || seq!['/', '\\', '.', '"', '$', '\0'].contains(character)
}

pub open spec fn measured_repair_database_name_rule(name: &str, accepted: bool) -> bool {
    accepted == (1 <= name.spec_bytes().len() <= 63
        && (forall |i: int| 0 <= i < name@.len() ==> !measured_repair_database_reserved(#[trigger] name@[i])))
}

pub open spec fn measured_repair_producer_rule(namespace: &str, issuer: &str, admitted: bool) -> bool {
    admitted == (text_valid(namespace@) && text_valid(issuer@))
}

pub open spec fn measured_repair_report_rule<E>(
    work: Option<Result<bool, E>>, apply: bool, report: Result<MeasuredRepairReport, &'static str>,
) -> bool {
    match work {
        None => report == Err("repair outcome uncertain; retry the same request"),
        Some(Err(_)) => report == Err("repair refused or incomplete; retain the exact request and inspect evidence"),
        Some(Ok(complete)) => report matches Ok(output) && output.complete == complete && output.dry_run == !apply,
    }
}


}
