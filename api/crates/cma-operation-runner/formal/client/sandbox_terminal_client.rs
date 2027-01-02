use cma_operation_runner::fenced_timeout::{sandbox_terminal_rules::*, Confirmed};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_forward_receipt(kind: MajorOpKind, receipt: SandboxForwardReceipt<u8,u16,u32,u64,u128>) {
    use SandboxForwardReceipt::*;
    use MajorOpKind::*;
    let ghost original = receipt;
    let routed = sandbox_forward_receipt(kind, receipt);
    let cold = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(ProvisionSandbox, ColdCreate(17u8));
    let wrong = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(ClaimPreparedSandbox, ColdCreate(17u8));
    let prepared = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(ClaimPreparedSandbox, PreparedCreate(23u16));
    let pause = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(PauseSandbox, Pause(31u32));
    let revive = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(ReviveSandbox, Revive(41u64));
    let image = sandbox_forward_receipt::<u8,u16,u32,u64,u128>(UpdateSandboxImage, ImageUpdate(47u128));
    let ghost matching = (kind is ProvisionSandbox && original is ColdCreate)
        || (kind is ClaimPreparedSandbox && original is PreparedCreate)
        || (kind is PauseSandbox && original is Pause)
        || (kind is ReviveSandbox && original is Revive)
        || (kind is UpdateSandboxImage && original is ImageUpdate);
    assert(cold == Some(ColdCreate(17u8)) && wrong is None && prepared == Some(PreparedCreate(23u16)) && pause == Some(Pause(31u32)) && revive == Some(Revive(41u64)) && image == Some(ImageUpdate(47u128)) && (routed is Some <==> matching) && (matching ==> routed == Some(original))); // checks sandbox_forward_receipt_result with sandbox_terminal_client::check_sandbox_forward_receipt in fenced_timeout::sandbox_terminal::terminal_route_keeps_the_kind_and_exact_receipt
}

pub fn check_sandbox_rollback_receipt(kind: MajorOpKind, receipt: SandboxRollbackReceipt<u8,u16,u32>) {
    use SandboxRollbackReceipt::*;
    use MajorOpKind::*;
    let ghost original = receipt;
    let routed = sandbox_rollback_receipt(kind, receipt);
    let cold = sandbox_rollback_receipt::<u8,u16,u32>(ProvisionSandbox, Create(17u8));
    let prepared = sandbox_rollback_receipt::<u8,u16,u32>(ClaimPreparedSandbox, Create(23u8));
    let wrong = sandbox_rollback_receipt::<u8,u16,u32>(ProvisionSandbox, Pause);
    let revive = sandbox_rollback_receipt::<u8,u16,u32>(ReviveSandbox, Revive(31u16));
    let image = sandbox_rollback_receipt::<u8,u16,u32>(UpdateSandboxImage, ImageUpdate(41u32));
    let paused = sandbox_rollback_receipt::<u8,u16,u32>(PauseSandbox, Pause);
    let ghost matching = ((kind is ProvisionSandbox || kind is ClaimPreparedSandbox) && original is Create)
        || (kind is PauseSandbox && original is Pause)
        || (kind is ReviveSandbox && original is Revive)
        || (kind is UpdateSandboxImage && original is ImageUpdate);
    assert(cold == Some(Create(17u8)) && prepared == Some(Create(23u8)) && wrong is None && revive == Some(Revive(31u16)) && image == Some(ImageUpdate(41u32)) && paused == Some(Pause) && (routed is Some <==> matching) && (matching ==> routed == Some(original))); // checks sandbox_rollback_receipt_result with sandbox_terminal_client::check_sandbox_rollback_receipt in fenced_timeout::sandbox_terminal::terminal_route_keeps_the_kind_and_exact_receipt
}

pub fn check_sandbox_terminal_trace() {
    let applied = sandbox_terminal_trace::<u8>(&Ok(Confirmed::Applied(())));
    let replayed = sandbox_terminal_trace::<u8>(&Ok(Confirmed::Replayed(())));
    let stale = sandbox_terminal_trace::<u8>(&Ok(Confirmed::StaleFence));
    let missing = sandbox_terminal_trace::<u8>(&Ok(Confirmed::Superseded));
    let unavailable = sandbox_terminal_trace::<u8>(&Err(17u8));
    assert(applied == Some("terminal_applied") && replayed is None && stale is None && missing is None && unavailable is None); // checks sandbox_terminal_trace_result with sandbox_terminal_client::check_sandbox_terminal_trace in fenced_timeout::sandbox_terminal::terminal_dispatch_trace_is_only_for_applied
}

}
