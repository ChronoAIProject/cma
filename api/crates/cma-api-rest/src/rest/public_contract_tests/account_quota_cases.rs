use std::sync::Arc;

use axum::Extension;
use layer2_core::{
    account_deletion::OwnerSessionAuthority, Authorization, Caller, Capability, SubjectId,
};

use super::Scenario;
use crate::rest::account_quota::{
    router, AccountQuota, AccountQuotaReader, DailyModelBudget, RequestRates, SandboxQuota,
};

struct Reader;

#[async_trait::async_trait]
impl AccountQuotaReader for Reader {
    async fn read(&self, caller: &Caller) -> AccountQuota {
        let (capacity, budget) = match caller.subject.as_str() {
            "owner" => (
                Some(SandboxQuota {
                    limit: 4,
                    used: 3,
                    available: 1,
                    observed_at: "2026-01-01T12:00:00Z".into(),
                }),
                DailyModelBudget::Active {
                    limit_units: 1_750,
                    available_units: Some(950),
                    reset_at: "2026-01-02T00:00:00Z".into(),
                },
            ),
            "other" => (None, DailyModelBudget::Inactive),
            _ => panic!("unexpected quota lookup"),
        };
        AccountQuota {
            sandbox_creation_services: vec!["service-a".into(), "service-b".into()],
            sandboxes: capacity,
            daily_model_budget: budget,
            request_rates: RequestRates {
                default_per_minute: 75,
                create_per_minute: 8,
                input_per_minute: 55,
                response_input_tier: true,
            },
        }
    }
}

pub(super) fn scenario(name: &str) -> Option<Scenario> {
    let mode = name.strip_prefix("account_quota_")?;
    let mut router = router(Arc::new(Reader));
    let (subject, authority) = match mode {
        "owner" => (Some("owner"), Some("owner")),
        "other" => (Some("other"), Some("other")),
        "mismatched" => (Some("other"), Some("owner")),
        "nonhuman" => (Some("owner"), None),
        "anonymous" => (None, None),
        "access_ready" => {
            router = router.layer(Extension(crate::rest::account_quota::AccessReady));
            (None, None)
        }
        "binding" => {
            router = router.layer(Extension(crate::AuthMethod::BindingKey {
                binding_id: "binding-fixture".into(),
            }));
            (Some("owner"), Some("owner"))
        }
        _ => panic!("unknown account quota contract scenario {mode}"),
    };
    if let Some(authority) = authority {
        router = router.layer(Extension(OwnerSessionAuthority::verified_personal(
            SubjectId::new(authority),
        )));
    }
    Some(Scenario {
        router,
        subject,
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
        symbols: Default::default(),
    })
}
