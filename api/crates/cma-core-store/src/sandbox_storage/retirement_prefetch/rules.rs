//! Field routing and required evidence of one raw retirement prefetch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PrefetchQueryValue {
    Text(&'static str),
    Int(i32),
    Long(i64),
    MinKey,
    MaxKey,
    Document(&'static [(&'static str, Self)]),
    Array(&'static [Self]),
}

/// Rule — Keep the exact legacy sequence bound, ascending scan and two-row limit.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures legacy_log_tail_query_rule(fields)))]
pub fn legacy_log_tail_query() -> &'static [(&'static str, PrefetchQueryValue)] {
    use PrefetchQueryValue::{Array, Document, Int, Long, MaxKey, MinKey, Text};

    &[
        ("localField", Text("_id")),
        ("foreignField", Text("agent_id")),
        (
            "let",
            Document(&[(
                "min_seq",
                Document(&[(
                    "$cond",
                    Array(&[
                        Document(&[(
                            "$or",
                            Array(&[
                                Document(&[(
                                    "$ne",
                                    Array(&[
                                        Document(&[("$type", Text("$agent_log_format_v1"))]),
                                        Text("missing"),
                                    ]),
                                )]),
                                Document(&[(
                                    "$not",
                                    Array(&[Document(&[(
                                        "$in",
                                        Array(&[
                                            Document(&[(
                                                "$type",
                                                Text("$agent_log_integrity_v1.head_seq"),
                                            )]),
                                            Array(&[Text("int"), Text("long")]),
                                        ]),
                                    )])]),
                                )]),
                                Document(&[(
                                    "$lt",
                                    Array(&[Text("$agent_log_integrity_v1.head_seq"), Long(0)]),
                                )]),
                            ]),
                        )]),
                        Document(&[("$literal", MaxKey)]),
                        Document(&[(
                            "$cond",
                            Array(&[
                                Document(&[(
                                    "$gt",
                                    Array(&[Text("$agent_log_integrity_v1.head_seq"), Long(0)]),
                                )]),
                                Text("$agent_log_integrity_v1.head_seq"),
                                Document(&[("$literal", MinKey)]),
                            ]),
                        )]),
                    ]),
                )]),
            )]),
        ),
        (
            "pipeline",
            Array(&[
                Document(&[(
                    "$match",
                    Document(&[(
                        "$expr",
                        Document(&[("$gte", Array(&[Text("$seq"), Text("$$min_seq")]))]),
                    )]),
                )]),
                Document(&[("$sort", Document(&[("seq", Int(1))]))]),
                Document(&[("$limit", Long(2))]),
            ]),
        ),
        ("as", Text("legacy_log_tail")),
    ]
}

/// Rule — Collect string command IDs and string Agent IDs with an Int32 or
/// Int64 turn, in that order, using their original key encodings.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures budget_keys_query_rule(fields)))]
pub fn budget_keys_query() -> &'static [(&'static str, PrefetchQueryValue)] {
    use PrefetchQueryValue::{Array, Document, Text};

    &[(
        "$concatArrays",
        Array(&[
            Document(&[(
                "$map",
                Document(&[
                    (
                        "input",
                        Document(&[(
                            "$filter",
                            Document(&[
                                ("input", Text("$unfinished_commands")),
                                ("as", Text("cmd")),
                                (
                                    "cond",
                                    Document(&[(
                                        "$eq",
                                        Array(&[
                                            Document(&[("$type", Text("$$cmd._id"))]),
                                            Text("string"),
                                        ]),
                                    )]),
                                ),
                            ]),
                        )]),
                    ),
                    ("as", Text("cmd")),
                    (
                        "in",
                        Document(&[("$concat", Array(&[Text("command:"), Text("$$cmd._id")]))]),
                    ),
                ]),
            )]),
            Document(&[(
                "$map",
                Document(&[
                    (
                        "input",
                        Document(&[(
                            "$filter",
                            Document(&[
                                ("input", Text("$agents")),
                                ("as", Text("ag")),
                                (
                                    "cond",
                                    Document(&[(
                                        "$and",
                                        Array(&[
                                            Document(&[(
                                                "$eq",
                                                Array(&[
                                                    Document(&[("$type", Text("$$ag._id"))]),
                                                    Text("string"),
                                                ]),
                                            )]),
                                            Document(&[(
                                                "$in",
                                                Array(&[
                                                    Document(&[(
                                                        "$type",
                                                        Text(
                                                            "$$ag.record.conversation.active_turn",
                                                        ),
                                                    )]),
                                                    Array(&[Text("int"), Text("long")]),
                                                ]),
                                            )]),
                                        ]),
                                    )]),
                                ),
                            ]),
                        )]),
                    ),
                    ("as", Text("ag")),
                    (
                        "in",
                        Document(&[(
                            "$concat",
                            Array(&[
                                Text("turn:"),
                                Text("$$ag._id"),
                                Text(":"),
                                Document(&[(
                                    "$toString",
                                    Text("$$ag.record.conversation.active_turn"),
                                )]),
                            ]),
                        )]),
                    ),
                ]),
            )]),
        ]),
    )]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchField {
    Agents,
    Batch,
}

/// Rule — Only the exact Agents field is decoded as the retained Agent list.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures prefetch_batch_field_rule(name, field)))]
pub fn prefetch_batch_field(name: &str) -> BatchField {
    if name == "agents" {
        BatchField::Agents
    } else {
        BatchField::Batch
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentField {
    LogTails,
    Record,
}

/// Rule — Captured log tails stay raw. Every other field belongs to the Agent record.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures prefetch_agent_field_rule(name, field)))]
pub fn prefetch_agent_field(name: &str) -> AgentField {
    if name == "legacy_log_tail" {
        AgentField::LogTails
    } else {
        AgentField::Record
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingEvidence {
    AgentId,
    LogTails,
    Agents,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PrefetchAgentId<I> {
    String(I),
    Missing,
    WrongType,
}

/// Rule — Preserve the exact string ID. Both absent and wrong-typed BSON
/// enter the existing missing-ID refusal before the tail-evidence check.
#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures prefetch_agent_id_rule(stored, id)))]
pub fn prefetch_agent_id<I>(stored: PrefetchAgentId<I>) -> Option<I> {
    match stored {
        PrefetchAgentId::String(id) => Some(id),
        PrefetchAgentId::Missing | PrefetchAgentId::WrongType => None,
    }
}

/// Rule — Each missing value is reported under its own stored field name.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures missing_evidence_text_rule(missing, text)))]
pub fn missing_evidence_text(missing: MissingEvidence) -> &'static str {
    match missing {
        MissingEvidence::AgentId => "missing retirement prefetch agent _id",
        MissingEvidence::LogTails => "missing retirement prefetch legacy_log_tail",
        MissingEvidence::Agents => "missing retirement prefetch agents",
    }
}

/// Rule — A captured Agent needs both values, and a missing ID is reported first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefetch_agent_evidence_rule(id, tails, result)))]
pub fn prefetch_agent_evidence<I, T>(
    id: Option<I>,
    tails: Option<T>,
) -> Result<(I, T), MissingEvidence> {
    let Some(id) = id else {
        return Err(MissingEvidence::AgentId);
    };
    let Some(tails) = tails else {
        return Err(MissingEvidence::LogTails);
    };
    Ok((id, tails))
}

/// Rule — A batch without its Agent list is refused, and an empty list is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefetch_batch_evidence_rule(agents, result)))]
pub fn prefetch_batch_evidence<A>(agents: Option<A>) -> Result<A, MissingEvidence> {
    match agents {
        Some(agents) => Ok(agents),
        None => Err(MissingEvidence::Agents),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MigratedDebtFence {
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MigratedDebtRow<'a> {
    pub fence: MigratedDebtFence,
    pub op_id_present: bool,
    pub resource_id_present: bool,
    pub resource_kind_present: bool,
    pub key: Option<&'a str>,
}

/// Rule — A migrated row occupies only its matching original fence and one of the three exact keys.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures migrated_debt_matches_rule(row, keys, fence, matches)))]
pub fn migrated_debt_matches(row: MigratedDebtRow<'_>, keys: [&str; 3], fence: i64) -> bool {
    let fence_matches = match row.fence {
        MigratedDebtFence::Int32(value) => value as i64 == fence,
        MigratedDebtFence::Int64(value) => value == fence,
        MigratedDebtFence::Other => return false,
    };
    if !fence_matches || row.op_id_present || row.resource_id_present || row.resource_kind_present {
        return false;
    }
    let Some(key) = row.key else {
        return false;
    };
    key == keys[0] || key == keys[1] || key == keys[2]
}
