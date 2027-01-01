use cma_sandbox_domain::turn_timeout::approval::{
    ApprovalBudget, ApprovalClockBounds, ApprovalLimits, ApprovalOperationBinding,
    PendingApprovalReceipt,
};
use cma_sandbox_domain::turn_timeout::TurnTimeoutError;

#[test]
fn approval_binding_and_clock_keep_their_original_boundaries() {
    let budget = ApprovalBudget::admit_budget(
        ApprovalLimits::default(),
        ApprovalClockBounds {
            offset_min_ms: 0,
            offset_max_ms: 0,
            valid_until_ms: 2_000,
        },
        1_000,
    )
    .unwrap();
    let binding = ApprovalOperationBinding {
        operation_id: " ".into(),
        model_attempt_id: "é".repeat(128),
        provider: "p".repeat(64),
        authority_digest: "A0".repeat(32),
    };
    for invalid in [
        ApprovalOperationBinding {
            operation_id: String::new(),
            ..binding.clone()
        },
        ApprovalOperationBinding {
            operation_id: "\u{0085}".into(),
            ..binding.clone()
        },
        ApprovalOperationBinding {
            model_attempt_id: "é".repeat(129),
            ..binding.clone()
        },
        ApprovalOperationBinding {
            provider: "p".repeat(65),
            ..binding.clone()
        },
        ApprovalOperationBinding {
            authority_digest: "G".repeat(64),
            ..binding.clone()
        },
        ApprovalOperationBinding {
            authority_digest: "A".repeat(63),
            ..binding.clone()
        },
    ] {
        assert_eq!(
            budget.register(invalid, 1_000),
            Err(TurnTimeoutError::Invalid)
        );
    }
    let budget = budget.register(binding.clone(), 1_000).unwrap();
    let receipt = PendingApprovalReceipt {
        binding,
        review_id: "review".into(),
        revision: 1,
        created_at_ms: 1_500,
        expires_at_ms: 3_000,
    };
    assert_eq!(
        budget.pending(&receipt, 2_000).unwrap().waiting_since_ms(),
        Some(1_500)
    );
    assert_eq!(
        budget.pending(&receipt, 2_001),
        Err(TurnTimeoutError::Conflict)
    );
}
