verus! {

impl BillingEpoch {
    pub closed spec fn numeric_value(self) -> u64 {
        self.0
    }
}

pub open spec fn billing_epoch_rule(value: i64, result: Result<BillingEpoch, AuthorityError>) -> bool {
    match result {
        Ok(epoch) => epoch.numeric_value() as int == value,
        Err(error) => error == AuthorityError::Malformed && value < 0,
    }
}

pub open spec fn legacy_authority_rule(
    observation: AuthorityObservation, result: Result<(), AuthorityError>,
) -> bool {
    let compatible = match observation {
        AuthorityObservation::Absent => true,
        AuthorityObservation::Retained { epoch, mode } =>
            epoch.numeric_value() == 0 && mode == BillingMode::Legacy,
    };
    if compatible { result == Ok(()) } else { result == Err(AuthorityError::UnsupportedExecution) }
}

}

verus! {

impl vstd::std_specs::convert::TryFromSpecImpl<i64> for BillingEpoch {
    open spec fn obeys_try_from_spec() -> bool {
        true
    }

    closed spec fn try_from_spec(value: i64) -> Result<Self, AuthorityError> {
        if value >= 0 {
            Ok(BillingEpoch(value as u64))
        } else {
            Err(AuthorityError::Malformed)
        }
    }
}

}
