use crate::hosted::live::acp::{Bridge, SIGN_IN_DEADLINE};
use crate::ingress_budget::diagnostic::text;
use crate::AdapterError;

impl Bridge {
    pub(super) async fn authenticate_owner(&self, hello: &serde_json::Value) -> crate::Result<()> {
        let methods = hello
            .get("authMethods")
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let chosen = methods
            .iter()
            .filter_map(|method| method.get("id").and_then(serde_json::Value::as_str))
            .find(|id| id.contains("device"))
            .ok_or_else(|| {
                AdapterError::Unsupported(text(
                    "runtime offers no remotely completable owner sign-in",
                ))
            })?;
        let _method_storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                policy.reserve(
                    crate::ingress_budget::IngressClass::Data,
                    crate::ingress_budget::AllocationPlan::new(
                        "authentication method JSON",
                        &[
                            chosen.len(),
                            11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>(),
                            "methodId".len(),
                        ],
                    )?,
                )
            })
            .transpose()?;
        self.call_within(
            "authenticate",
            serde_json::json!({ "methodId": chosen }),
            SIGN_IN_DEADLINE,
        )
        .await
        .map_err(|error| error.context("owner sign-in did not complete"))?;
        Ok(())
    }
}
