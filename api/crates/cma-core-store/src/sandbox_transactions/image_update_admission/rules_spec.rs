verus! {
    pub open spec fn image_admission_epoch_rule(
        observed: i64, previous: Option<&str>, credential: CredentialReceiver<'_>,
        requested: &str, result: Option<i64>,
    ) -> bool {
        let valid = match credential {
            CredentialReceiver::Absent => true,
            CredentialReceiver::Malformed => false,
            CredentialReceiver::Grant { epoch, member } => match epoch {
                Some(epoch) => epoch > 0 && epoch <= observed
                    && (epoch != observed || (member matches Some(name) && name@.len() > 0)),
                None => false,
            }
        };
        let credential_changed = match credential {
            CredentialReceiver::Grant { epoch, member } =>
                (epoch == Some(observed)) && (member matches Some(name) && name@ != requested@),
            _ => false,
        };
        let changed = credential_changed
            || (previous matches Some(name) && name@ != requested@);
        if !valid {
            result is None
        } else if !changed {
            result == Some(observed)
        } else if observed == i64::MAX {
            result is None
        } else {
            result matches Some(epoch) && epoch as int == observed as int + 1
        }
    }

    pub open spec fn image_admission_conflict_rule(fence: AdmissionFence, result: bool) -> bool {
        result <==> fence is Stale
    }

    pub open spec fn image_admission_filter_rule(
        epoch: i64, lease_until_ms: i64, deadline_at_ms: i64, result: ImageAdmissionFilterFields,
    ) -> bool {
        &&& result.stored_lease@ == "op_lease"@
        &&& result.owner@ == "owner"@
        &&& result.revision@ == "revision"@
        &&& result.revision_error@ == "image update revision"@
        &&& (result.checks@[0] matches ImageAdmissionCheck::UnchangedLease { path }
            && path@ == "$op_lease"@)
        &&& (result.checks@[1] matches ImageAdmissionCheck::UnchangedEpoch { path, default, expected }
            && path@ == "$owner_epoch"@ && default == 1 && expected == epoch)
        &&& (result.checks@[2] matches ImageAdmissionCheck::Before { clock, cutoff_ms }
            && clock@ == "$$NOW"@ && cutoff_ms == lease_until_ms)
        &&& (result.checks@[3] matches ImageAdmissionCheck::Before { clock, cutoff_ms }
            && clock@ == "$$NOW"@ && cutoff_ms == deadline_at_ms)
    }
}
