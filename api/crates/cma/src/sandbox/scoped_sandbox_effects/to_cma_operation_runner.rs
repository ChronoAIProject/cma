//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(in crate::sandbox) fn trace_dispatch(ctx: &OperationContext, event: &'static str) {
    if tracing::enabled!(target: "cma_sandbox_dispatch", tracing::Level::DEBUG) {
        use sha2::{Digest, Sha256};
        tracing::debug!(
            target: "cma_sandbox_dispatch",
            parent: None,
            event,
            kind = ?ctx.lease.op_kind,
            sandbox_sha256 = %format_args!("{:x}", Sha256::digest(ctx.sandbox_id.as_str())),
            operation_sha256 = %format_args!("{:x}", Sha256::digest(&ctx.lease.op_id)),
            op_fence = ctx.lease.op_fence,
            receiver_epoch = ctx.owner_epoch,
            runtime_generation = ctx.runtime_generation,
            "Sandbox operation dispatch"
        );
    }
}
