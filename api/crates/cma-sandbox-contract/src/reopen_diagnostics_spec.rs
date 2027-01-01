verus! {

pub open spec fn reopen_error_label_rule(error: &AdapterError, label: &str) -> bool {
    &&& (error is PromptNotWritten) == (label@ == "prompt_not_written"@)
    &&& (error is InputAuthorityUnavailable) == (label@ == "input_authority_unavailable"@)
    &&& (error is Unavailable) == (label@ == "unavailable"@)
    &&& (error is DesktopStarting) == (label@ == "desktop_starting"@)
    &&& (error is DesktopFailed) == (label@ == "desktop_failed"@)
    &&& (error is NativeClaimNotReady) == (label@ == "native_claim_not_ready"@)
    &&& (error is Rejected) == (label@ == "rejected"@)
    &&& (error is InitializeWorkspaceDiscarded) == (label@ == "workspace_initialize_discarded"@)
    &&& (error is StaleFence) == (label@ == "stale_fence"@)
    &&& (error is AdmittedSandboxSpecDrift) == (label@ == "sandbox_spec_drift"@)
    &&& (error is NativePoolBindingUidMismatch) == (label@ == "native_pool_binding_uid_mismatch"@)
    &&& (error is NativePoolTargetWatermarkDrift) == (label@ == "target_watermark_drift"@)
    &&& (error is NativePoolTargetSuperseded) == (label@ == "target_superseded"@)
    &&& (error is NativePoolDrainAttachedMember) == (label@ == "spare_drain_attached_member"@)
    &&& (error is NativePoolDrainUnrecordedClaim) == (label@ == "spare_drain_unrecorded_claim"@)
    &&& (error is NativePoolConfigurationDrift) == (label@ == "native_pool_configuration_drift"@)
    &&& (error is NativePoolDefinitionAbsent) == (label@ == "native_pool_definition_absent"@)
    &&& (error is AccessRevoked) == (label@ == "access_revoked"@)
    &&& (error is SkillUpgradeRefused) == (label@ == "skill_upgrade_refused"@)
    &&& (error is OperationIdentityConflict) == (label@ == "operation_identity_conflict"@)
    &&& (error is RuntimeLedgerHold) == (label@ == "runtime_ledger_hold"@)
    &&& (error is RuntimeStartupHold) == (label@ == "runtime_startup_hold"@)
    &&& (error is AtCapacity) == (label@ == "at_capacity"@)
    &&& (error is TransactionCleanupCapacityExhausted) == (label@ == "transaction_cleanup_capacity_exhausted"@)
    &&& (error is RuntimeCapacity) == (label@ == "runtime_capacity"@)
    &&& (error is Unsupported) == (label@ == "unsupported"@)
    &&& (error is RuntimeContractMismatch) == (label@ == "runtime_contract_mismatch"@)
    &&& (error is RuntimeTargetStartupExited) == (label@ == "runtime_target_startup_exited"@)
}

pub open spec fn reopen_result_label_rule<T>(result: &crate::Result<T>, label: &str) -> bool {
    match result {
        Ok(_) => label@ == "ok"@,
        Err(error) => reopen_error_label_rule(error, label),
    }
}

pub open spec fn reopen_failure_rule(outcome: &str) -> bool {
    outcome@ != "ok"@ && outcome@ != "cancelled"@
}

}
