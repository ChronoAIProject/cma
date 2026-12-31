use std::future::ready;
use std::sync::Mutex;

use cma_sandbox_ops::credential_material::CredentialError;
use cma_sandbox_ops::credential_provenance::{
    run_with_ordinary_credential, SandboxCredentialProvenance,
};
use layer2_core::SandboxId;

struct Provenance {
    result: Result<(), CredentialError>,
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl SandboxCredentialProvenance for Provenance {
    async fn require_ordinary(&self, sandbox_id: &SandboxId) -> Result<(), CredentialError> {
        assert_eq!(sandbox_id.as_str(), "original-sandbox");
        self.calls.lock().unwrap().push("provenance");
        self.result.clone()
    }
}

#[tokio::test]
async fn ordinary_credential_effect_waits_for_provenance() {
    let sandbox = SandboxId("original-sandbox".into());
    let denied = CredentialError::Unavailable("original provenance refusal".into());
    let provider_error = CredentialError::Security("original provider refusal".into());
    for (result, effect, expected, trace) in [
        (
            Err(denied.clone()),
            Ok(27),
            Err(denied),
            &["provenance"][..],
        ),
        (Ok(()), Ok(27), Ok(27), &["provenance", "effect"][..]),
        (
            Ok(()),
            Err(provider_error.clone()),
            Err(provider_error),
            &["provenance", "effect"][..],
        ),
    ] {
        let provenance = Provenance {
            result,
            calls: Mutex::new(Vec::new()),
        };
        let observed = run_with_ordinary_credential(&provenance, &sandbox, || {
            provenance.calls.lock().unwrap().push("effect");
            ready(effect)
        })
        .await;
        assert_eq!(observed, expected);
        assert_eq!(*provenance.calls.lock().unwrap(), trace);
    }
}
