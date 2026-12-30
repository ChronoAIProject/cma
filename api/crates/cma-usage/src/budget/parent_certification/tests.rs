use super::*;
use crate::budget::BudgetPolicy;

struct FixtureVerifier;

impl ParentCloseVerifier for FixtureVerifier {
    type Proof = ();

    fn verify(&self, _: &ParentExecution, _: &()) -> Result<ExecutionClose, BudgetError> {
        Err(BudgetError::Unavailable)
    }
}

struct FixtureClose(std::cell::RefCell<Option<ExecutionClose>>);

impl ParentCloseVerifier for FixtureClose {
    type Proof = ();

    fn verify(&self, _: &ParentExecution, _: &()) -> Result<ExecutionClose, BudgetError> {
        self.0.borrow_mut().take().ok_or(BudgetError::Unavailable)
    }
}

fn parent() -> ParentExecution {
    ParentExecution {
        owner: SubjectId::new("owner"),
        agent: AgentId("agt_fixture".into()),
        turn_sequence: NonZeroU64::new(3).unwrap(),
        runtime_generation: NonZeroU64::new(4).unwrap(),
        execution_id: "execution".into(),
        producer: "fixture-producer".into(),
        protocol_version: NonZeroU32::MIN,
    }
}

fn receipt(execution: ParentExecution, units: u64) -> MainExecutionReceipt {
    MainExecutionReceipt {
        execution,
        id: "receipt".into(),
        digest: [1; 32],
        input_tokens: units,
        output_tokens: 0,
        model_calls: 2,
    }
}

fn verify(
    parent: &ParentExecution,
    result: ExecutionClose,
) -> Result<Option<VerifiedParentClose>, BudgetError> {
    VerifiedParentClose::verify(
        &FixtureClose(std::cell::RefCell::new(Some(result))),
        parent,
        &(),
    )
}

fn closed(parent: &ParentExecution, units: u64) -> VerifiedParentClose {
    verify(
        parent,
        ExecutionClose::MainExecution(receipt(parent.clone(), units)),
    )
    .unwrap()
    .unwrap()
}

fn reservation() -> TurnReservation {
    let mut reservation = TurnReservation::new(
        BudgetPolicy {
            owner_day_limit: 1000,
            turn_limit: 100,
            max_calls_per_turn: 4,
            day_timezone: "UTC".into(),
            input_token_units: 1,
            output_token_units: 1,
            max_unobserved_units: 1,
            usage_timeout_seconds: 30,
        },
        86400,
    );
    reservation.observe(7, 3, 86401).unwrap();
    reservation
}

#[test]
fn only_final_main_execution_from_the_bound_authority_is_accepted() {
    let parent = parent();
    assert!(verify(&parent, ExecutionClose::Unresolved)
        .unwrap()
        .is_none());
    assert_eq!(
        verify(&parent, ExecutionClose::AuxiliaryExecution).err(),
        Some(BudgetError::Unavailable)
    );
    assert_eq!(
        VerifiedParentClose::verify(&FixtureVerifier, &parent, &()).err(),
        Some(BudgetError::Unavailable)
    );
    for other in [
        ParentExecution {
            owner: SubjectId::new("other"),
            ..parent.clone()
        },
        ParentExecution {
            agent: AgentId("agt_other".into()),
            ..parent.clone()
        },
        ParentExecution {
            turn_sequence: NonZeroU64::MIN,
            ..parent.clone()
        },
        ParentExecution {
            runtime_generation: NonZeroU64::MIN,
            ..parent.clone()
        },
        ParentExecution {
            execution_id: "other".into(),
            ..parent.clone()
        },
        ParentExecution {
            producer: "other".into(),
            ..parent.clone()
        },
        ParentExecution {
            protocol_version: NonZeroU32::new(2).unwrap(),
            ..parent.clone()
        },
    ] {
        assert_eq!(
            verify(&parent, ExecutionClose::MainExecution(receipt(other, 10))).err(),
            Some(BudgetError::Unavailable)
        );
    }
    let mut invalid = receipt(parent.clone(), 10);
    invalid.id = " ".into();
    assert_eq!(
        verify(&parent, ExecutionClose::MainExecution(invalid)).err(),
        Some(BudgetError::Unavailable)
    );
}

#[test]
fn receipt_replay_requires_both_persistent_bindings() {
    let parent = parent();
    let proof = closed(&parent, 10);
    let binding = proof.binding();
    let other = ReceiptBinding {
        execution: ParentExecution {
            execution_id: "other".into(),
            ..parent.clone()
        },
        id: binding.id.clone(),
        digest: binding.digest,
    };
    let different_digest = ReceiptBinding {
        execution: parent.clone(),
        id: binding.id.clone(),
        digest: [2; 32],
    };
    let reservation = reservation();
    let plan = |parent_slot, producer_slot| {
        proof.plan(
            &parent,
            ReceiptSlots {
                parent: parent_slot,
                producer: producer_slot,
            },
            &reservation,
            None,
        )
    };
    assert_eq!(
        plan(None, None),
        Ok(SettlementPlan::PendingTerminal {
            retained_units: 100
        })
    );
    assert_eq!(
        plan(Some(binding), Some(binding)),
        Ok(SettlementPlan::ReadExisting)
    );
    for slots in [
        (None, Some(&other)),
        (Some(&different_digest), Some(&different_digest)),
        (Some(binding), None),
        (None, Some(binding)),
    ] {
        assert_eq!(plan(slots.0, slots.1), Err(BudgetError::Unavailable));
    }
}

#[test]
fn early_close_holds_at_least_existing_liability_and_full_final_usage() {
    let parent = parent();
    let mut reservation = reservation();
    reservation.reserved_units = 130;
    for (units, retained_units) in [(10, 130), (130, 130), (200, 200)] {
        assert_eq!(
            closed(&parent, units).plan(&parent, ReceiptSlots::default(), &reservation, None),
            Ok(SettlementPlan::PendingTerminal { retained_units }),
        );
    }
    for units in [9, i64::MAX as u64 + 1] {
        assert_eq!(
            closed(&parent, units).plan(&parent, ReceiptSlots::default(), &reservation, None),
            Err(BudgetError::Unavailable),
        );
    }
}

#[test]
fn late_close_corrects_the_first_debit_at_its_original_attribution() {
    let parent = parent();
    let mut reservation = reservation();
    reservation.settled = true;
    let platform = Some(BookedPlatformPeriod {
        start: 0,
        shard: Some(2),
    });
    let original = OriginalParentDebit {
        booked_at: 86402,
        owner_day: 1,
        units: 120,
        platform,
    };
    let mut owner = OwnerBudget {
        day: 1,
        spent: 150,
        reserved: 0,
        token_units: Some([1, 1]),
        day_timezone: Some("UTC".into()),
    };
    for (final_units, delta) in [(10, -110), (120, 0), (160, 40)] {
        assert_eq!(
            closed(&parent, final_units).plan(
                &parent,
                ReceiptSlots::default(),
                &reservation,
                Some((&original, &owner))
            ),
            Ok(SettlementPlan::CorrectBooked {
                final_units,
                model_calls: 2,
                delta,
                owner_day: 1,
                owner_spent: Some((150_i64 + delta) as u64),
                platform,
            }),
        );
    }
    owner.day = 2;
    owner.spent = 88;
    assert_eq!(
        closed(&parent, 10).plan(
            &parent,
            ReceiptSlots::default(),
            &reservation,
            Some((&original, &owner))
        ),
        Ok(SettlementPlan::CorrectBooked {
            final_units: 10,
            model_calls: 2,
            delta: -110,
            owner_day: 1,
            owner_spent: None,
            platform,
        }),
    );
    assert_eq!(owner.spent, 88);
    assert_eq!(
        closed(&parent, 9).plan(
            &parent,
            ReceiptSlots::default(),
            &reservation,
            Some((&original, &owner))
        ),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        closed(&parent, 10).plan(&parent, ReceiptSlots::default(), &reservation, None),
        Err(BudgetError::Unavailable)
    );

    owner.day = 1;
    owner.spent = i64::MAX as u64;
    assert_eq!(
        closed(&parent, 160).plan(
            &parent,
            ReceiptSlots::default(),
            &reservation,
            Some((&original, &owner))
        ),
        Err(BudgetError::Unavailable)
    );
    owner.spent = 119;
    assert_eq!(
        closed(&parent, 10).plan(
            &parent,
            ReceiptSlots::default(),
            &reservation,
            Some((&original, &owner))
        ),
        Err(BudgetError::Unavailable)
    );
    owner.spent = 150;
    owner.token_units = Some([2, 1]);
    assert_eq!(
        closed(&parent, 10).plan(
            &parent,
            ReceiptSlots::default(),
            &reservation,
            Some((&original, &owner))
        ),
        Err(BudgetError::Unavailable)
    );
}

#[test]
fn waiting_expires_and_recovery_revalidates_before_admission() {
    use AuxiliaryParentState::{Applied, AwaitingCertificate, Ineligible};

    for state in [AwaitingCertificate, Applied, Ineligible] {
        assert_eq!(
            auxiliary_readiness(state, true, 5, 10, || panic!("possible prior send")),
            Err(BudgetError::Unavailable)
        );
    }
    for state in [AwaitingCertificate, Applied] {
        assert_eq!(
            auxiliary_readiness(state, false, 10, 10, || panic!("expired")),
            Err(BudgetError::Unavailable)
        );
    }
    assert_eq!(
        auxiliary_readiness(Ineligible, false, 5, 10, || panic!("ineligible")),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        auxiliary_readiness(AwaitingCertificate, false, 5, 10, || panic!(
            "no certificate"
        )),
        Ok(AuxiliaryReadiness::Wait)
    );
    assert_eq!(
        auxiliary_readiness(Applied, false, 9, 10, || Err(BudgetError::OwnerExhausted)),
        Err(BudgetError::OwnerExhausted)
    );
    assert_eq!(
        auxiliary_readiness(Applied, false, 9, 10, || Ok(())),
        Ok(AuxiliaryReadiness::RecheckPassed)
    );
}

#[test]
fn retained_certification_amounts_keep_signed_boundaries() {
    let mut reservation = reservation();
    reservation.observed = 30;
    assert_eq!(pending_liability(&reservation, 30), Ok(100));
    assert_eq!(pending_liability(&reservation, 101), Ok(101));
    assert_eq!(
        pending_liability(&reservation, 29),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        pending_liability(&reservation, i64::MAX as u64),
        Ok(i64::MAX as u64)
    );
    assert_eq!(
        pending_liability(&reservation, i64::MAX as u64 + 1),
        Err(BudgetError::Unavailable)
    );

    assert_eq!(debit_correction(9, 12), Ok(-3));
    assert_eq!(debit_correction(12, 9), Ok(3));
    assert_eq!(debit_correction(0, i64::MAX as u64), Ok(-i64::MAX));
    assert_eq!(debit_correction(i64::MAX as u64, 0), Ok(i64::MAX));
    assert_eq!(
        debit_correction(0, i64::MAX as u64 + 1),
        Err(BudgetError::Unavailable)
    );
}
