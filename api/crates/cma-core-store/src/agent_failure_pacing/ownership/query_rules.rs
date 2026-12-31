//! What work discovery asks the server to check before it leaves an Agent to its reconnect hint.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("query_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventLevel {
    Warn,
    Debug,
}

// Rule — Only a hint that could not be read is a warning.
#[cfg_attr(verus_keep_ghost, verus_spec(level => ensures hint_event_level_rule(event, level)))]
pub fn hint_event_level(event: &str) -> EventLevel {
    if event == "unavailable" {
        EventLevel::Warn
    } else {
        EventLevel::Debug
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldText {
    Owner,
    Sandbox,
    Workspace,
    Worktree,
    Conversation,
    ReadyAt,
    RuntimeId,
    RuntimeVersion,
    BoundAt,
}

/// One text of the hint key beside the stored column that must hold the same text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TextColumn {
    pub field: HoldText,
    pub key: &'static str,
    pub stored: &'static str,
}

// Rule — Every text of the key is compared with its own column of the Agent or of the joined Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(columns => ensures hold_texts_rule(columns)))]
pub fn hold_texts() -> [TextColumn; 9] {
    let columns = [
        TextColumn {
            field: HoldText::Owner,
            key: "owner",
            stored: "$record.owner",
        },
        TextColumn {
            field: HoldText::Sandbox,
            key: "sandbox",
            stored: "$record.sandbox_id",
        },
        TextColumn {
            field: HoldText::Workspace,
            key: "workspace",
            stored: "$record.workspace_id",
        },
        TextColumn {
            field: HoldText::Worktree,
            key: "worktree",
            stored: "$record.worktree_id",
        },
        TextColumn {
            field: HoldText::Conversation,
            key: "conversation",
            stored: "$record.conversation.conversation_id",
        },
        TextColumn {
            field: HoldText::ReadyAt,
            key: "ready_at",
            stored: "$record.work.ready_at",
        },
        TextColumn {
            field: HoldText::RuntimeId,
            key: "runtime_id",
            stored: "$_ownership_retry_parent.record.runtime.runtime_id",
        },
        TextColumn {
            field: HoldText::RuntimeVersion,
            key: "runtime_version",
            stored: "$_ownership_retry_parent.record.runtime.runtime_version",
        },
        TextColumn {
            field: HoldText::BoundAt,
            key: "bound_at",
            stored: "$_ownership_retry_parent.record.runtime.bound_at",
        },
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |field: HoldText| #[trigger] compares_text(columns@, field) by {
            let at: int = match field {
                HoldText::Owner => 0, HoldText::Sandbox => 1, HoldText::Workspace => 2,
                HoldText::Worktree => 3, HoldText::Conversation => 4, HoldText::ReadyAt => 5,
                HoldText::RuntimeId => 6, HoldText::RuntimeVersion => 7, HoldText::BoundAt => 8,
            };
            assert(columns@[at].field == field);
        }
    }
    columns
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldNumber {
    Generation,
    Attempts,
    CommandGeneration,
    HighWater,
}

/// One number of the hint key beside its stored column.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NumberColumn {
    pub field: HoldNumber,
    pub key: &'static str,
    pub stored: &'static str,
    /// The first and the last accepted number.
    pub from: i64,
    pub to: i64,
    /// A column that is not stored counts as zero.
    pub missing_is_zero: bool,
    /// The column must be a 64-bit integer.
    pub long_only: bool,
}

// Rule — Every required number of the key is compared with its own column in the reader's range. Only the command counter and the generation high water count as zero when they are not stored, and only the command counter must be a 64-bit integer.
#[cfg_attr(verus_keep_ghost, verus_spec(columns => ensures hold_numbers_rule(columns)))]
pub fn hold_numbers() -> [NumberColumn; 4] {
    let columns = [
        NumberColumn {
            field: HoldNumber::Generation,
            key: "generation",
            stored: "$record.conversation.runtime_generation",
            from: 1,
            to: i64::MAX,
            missing_is_zero: false,
            long_only: false,
        },
        NumberColumn {
            field: HoldNumber::Attempts,
            key: "attempts",
            stored: "$record.work.attempts",
            from: 0,
            to: u32::MAX as i64,
            missing_is_zero: false,
            long_only: false,
        },
        NumberColumn {
            field: HoldNumber::CommandGeneration,
            key: "command_generation",
            stored: "$agent_command_admission_fence",
            from: 0,
            to: i64::MAX,
            missing_is_zero: true,
            long_only: true,
        },
        NumberColumn {
            field: HoldNumber::HighWater,
            key: "high_water",
            stored: "$_ownership_retry_parent.record.lifecycle.runtime_generation_high_water",
            from: 0,
            to: i64::MAX,
            missing_is_zero: true,
            long_only: false,
        },
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |field: HoldNumber| #[trigger] compares_number(columns@, field) by {
            let at: int = match field {
                HoldNumber::Generation => 0, HoldNumber::Attempts => 1,
                HoldNumber::CommandGeneration => 2, HoldNumber::HighWater => 3,
            };
            assert(columns@[at].field == field);
        }
        assert forall |texts: &[usize], numbers: &crate::agent_failure_pacing::ownership::rules::HoldNumbers| texts@.len() == 0 && numbers.provision_generation is None implies
            (#[trigger] crate::agent_failure_pacing::ownership::rules::hold_key_valid_rule(texts, None, numbers, true) <==> numbers_kept(columns@, numbers)) by {
            assert(number_kept(columns@[0], numbers) <==> numbers.generation >= 1);
            assert(number_kept(columns@[1], numbers) <==> 0 <= numbers.attempts <= u32::MAX);
            assert(number_kept(columns@[2], numbers) <==> numbers.command_generation >= 0);
            assert(number_kept(columns@[3], numbers) <==> numbers.high_water >= 0);
        }
    }
    columns
}

/// The key fields that a runtime may leave out.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OptionalColumns {
    pub boot: &'static str,
    pub provision: &'static str,
    /// A stored null and a missing column are the same absence.
    pub missing_is_null: bool,
    /// The first accepted provision generation.
    pub provision_from: i64,
}

// Rule — The boot ID and the provision generation may be absent, but then they must be absent on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(columns => ensures hold_optional_rule(columns)))]
pub fn hold_optional() -> OptionalColumns {
    OptionalColumns {
        boot: "boot_id",
        provision: "provision_generation",
        missing_is_null: true,
        provision_from: 1,
    }
}

/// Two columns that must hold the same value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EqualColumns {
    pub parent: &'static str,
    pub other: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentJoin {
    /// The record and the row of the Sandbox name the Sandbox and the owner of the Agent.
    pub record_id: EqualColumns,
    pub record_owner: EqualColumns,
    pub row_id: EqualColumns,
    pub row_owner: EqualColumns,
    pub revisions: EqualColumns,
    /// The first accepted revision of both columns.
    pub revision_from: i64,
    /// The Agent columns that must be absent.
    pub agent_absent: [&'static str; 2],
}

// Rule — The joined Sandbox is the parent of the Agent in its row and in its record, both at one positive revision, and the Agent has no stop request and is not deleted.
#[cfg_attr(verus_keep_ghost, verus_spec(join => ensures parent_join_rule(join)))]
pub fn parent_join() -> ParentJoin {
    ParentJoin {
        record_id: EqualColumns {
            parent: "$_ownership_retry_parent.record.id",
            other: "$record.sandbox_id",
        },
        record_owner: EqualColumns {
            parent: "$_ownership_retry_parent.record.owner",
            other: "$record.owner",
        },
        row_id: EqualColumns {
            parent: "$_ownership_retry_parent._id",
            other: "$record.sandbox_id",
        },
        row_owner: EqualColumns {
            parent: "$_ownership_retry_parent.owner",
            other: "$record.owner",
        },
        revisions: EqualColumns {
            parent: "$_ownership_retry_parent.revision",
            other: "$_ownership_retry_parent.record.revision",
        },
        revision_from: 1,
        agent_absent: ["requested_stop_reason", "deleted_at"],
    }
}

/// Lifecycle work of the Sandbox that ends a hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleWork {
    CheckpointCapture,
    RuntimeUpdate,
    RuntimeProvision,
    SuspendedRuntime,
    HomeRecovery,
    UnpublishedRecovery,
}

// Rule — Each lifecycle work keeps its stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures lifecycle_name_rule(work, name)))]
pub fn lifecycle_name(work: LifecycleWork) -> &'static str {
    match work {
        LifecycleWork::CheckpointCapture => "checkpoint_capture",
        LifecycleWork::RuntimeUpdate => "runtime_update",
        LifecycleWork::RuntimeProvision => "runtime_provision",
        LifecycleWork::SuspendedRuntime => "suspended_runtime",
        LifecycleWork::HomeRecovery => "home_recovery",
        LifecycleWork::UnpublishedRecovery => "unpublished_recovery",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct QuietParent {
    pub status: SandboxStatus,
    pub absent: [LifecycleWork; 6],
    /// A retirement archive must be absent or verified.
    pub archive_settled: bool,
}

// Rule — The server holds an Agent only under an Active Sandbox without any lifecycle work or pending archive.
#[cfg_attr(verus_keep_ghost, verus_spec(parent => ensures quiet_parent_rule(parent)))]
pub fn quiet_parent() -> QuietParent {
    let parent = QuietParent {
        status: SandboxStatus::Active,
        absent: [
            LifecycleWork::CheckpointCapture,
            LifecycleWork::RuntimeUpdate,
            LifecycleWork::RuntimeProvision,
            LifecycleWork::SuspendedRuntime,
            LifecycleWork::HomeRecovery,
            LifecycleWork::UnpublishedRecovery,
        ],
        archive_settled: true,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |work: LifecycleWork| #[trigger] parent.absent@.contains(work) by {
            let at: int = match work {
                LifecycleWork::CheckpointCapture => 0, LifecycleWork::RuntimeUpdate => 1,
                LifecycleWork::RuntimeProvision => 2, LifecycleWork::SuspendedRuntime => 3,
                LifecycleWork::HomeRecovery => 4, LifecycleWork::UnpublishedRecovery => 5,
            };
            assert(parent.absent@[at] == work);
        }
        assert forall |sandbox: &crate::agent_failure_pacing::ownership::rules::HoldSandbox| #[trigger] parent_is_quiet(parent, sandbox) implies
            !lifecycle_present(sandbox, LifecycleWork::CheckpointCapture)
            && !lifecycle_present(sandbox, LifecycleWork::RuntimeUpdate)
            && !lifecycle_present(sandbox, LifecycleWork::RuntimeProvision)
            && !lifecycle_present(sandbox, LifecycleWork::SuspendedRuntime)
            && !lifecycle_present(sandbox, LifecycleWork::HomeRecovery)
            && !lifecycle_present(sandbox, LifecycleWork::UnpublishedRecovery) by {}
    }
    parent
}
