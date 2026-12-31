use std::future::Future;

use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::v4::{RotateCredentialRequest, RotateCredentialResponse};

use super::credential_rotation_policy::{
    credential_receipt_disposition, credential_route_allowed, credential_route_to_inspect,
    CredentialReceiptDisposition,
};

// formal: blocked — Verify the original receiver, then inspect and rotate through the exact supplied operations. | Existing provider I/O and receiver verification | Delegate the inspection plan, route capability and exact acknowledgement to the checked rotation rules. | credential_rotation::credential_rotation_keeps_effect_order_and_refusals
pub async fn rotate_credential_exact<E, Verify, Inspect, Rotate>(
    request: &RotateCredentialRequest,
    verify_target: Verify,
    inspect_receiver: impl FnOnce() -> Inspect,
    rotate: impl FnOnce() -> Rotate,
    unsupported: impl FnOnce(&'static str) -> E,
    rejected: impl FnOnce(&'static str) -> E,
) -> Result<RotateCredentialResponse, E>
where
    Verify: Future<Output = Result<(), E>>,
    Inspect: Future<Output = Result<RuntimeStatus, E>>,
    Rotate: Future<Output = Result<RotateCredentialResponse, E>>,
{
    verify_target.await?;
    if let Some(route) = credential_route_to_inspect(&request.request.credential.github_route) {
        let status = inspect_receiver().await?;
        if !credential_route_allowed(
            route.repository_scope.is_some(),
            status.exact_github_credential_route,
            status.github_repository_scope,
        ) {
            return Err(unsupported(
                "runtime cannot enforce the bound credential route",
            ));
        }
    }
    let response = rotate().await?;
    match credential_receipt_disposition(
        (request.authority_fence, &request.request.rt_op_id),
        (response.authority_fence, &response.receipt.rt_op_id),
        response.receipt.installed,
    ) {
        CredentialReceiptDisposition::AuthorityMismatch => Err(rejected(
            "runtime receipt changed mutation authority or operation identity",
        )),
        CredentialReceiptDisposition::NotInstalled => {
            Err(rejected("runtime did not install the bound credential"))
        }
        CredentialReceiptDisposition::Installed => Ok(response),
    }
}
