verus! {
pub open spec fn visible(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> 32 < #[trigger] bytes[i] < 127
}

pub open spec fn binding_text_rule(bytes: &[u8], result: bool) -> bool {
    result <==> visible(bytes@)
}

pub open spec fn usable_token(t: Issued) -> bool {
    &&& !t.error && !t.refresh && t.bearer && 1 <= t.lifetime <= 300
    &&& t.token@.len() > 0 && visible(t.token@)
    &&& t.count == 5 && (forall |i: int| 0 <= i < 5 ==> t.scopes@[i])
    &&& t.services && t.limited is Some && !t.limited->Some_0
}

pub open spec fn publication_rule(o: Observation, r: Action) -> bool {
    use Action::*;
    match o {
        Observation::Unsupported { writing } => r == if writing { Refuse } else { Unavailable },
        Observation::Mark { owner, present, text, stage } => {
            let broken = text.is_none() || text.unwrap()@.len() == 0;
            let found = owner && present && !broken;
            &&& r is InvalidOwner <==> !owner
            &&& r is InvalidMark <==> owner && present && broken
            &&& r is CheckStanding <==> found && stage is Initial
            &&& r is CreateMark <==> owner && !present && (stage is Initial || stage is Memory)
            &&& r is Unavailable <==> owner && !present && !(stage is Initial || stage is Memory)
            &&& r is UseMark <==> found && !(stage is Initial)
        },
        Observation::Admission { closed, reuse } => {
            &&& r is Closed <==> closed
            &&& r is UseMark <==> !closed && reuse
            &&& r is CreateMark <==> !closed && !reuse
        },
        Observation::Prepare { mark, handle, expected } =>
            r == if handle && !(expected is Unfenced) && mark@.len() > 0 { TakeFence } else { Refuse },
        Observation::Fence { before, now, closed, expected } => {
            let held = !(expected is Unfenced) && now.is_some() && now.unwrap()@ =~= before@;
            &&& r is Refuse <==> !held || (closed is Some && closed->Some_0)
            &&& r is CheckStanding <==> held && closed.is_none()
            &&& held && closed is Some && !closed->Some_0 ==> r == Write(expected)
        },
        Observation::Finish { admission, outcome } => {
            &&& r is Confirmed <==> outcome is Committed
            &&& r is Commit <==> outcome is Written
            &&& r is Unavailable <==> outcome is Uncertain
            &&& r is RetryTransaction <==> admission && outcome is ConfirmedRetry
            &&& r is Closed <==> admission && outcome is Refused
            &&& r is Invalid <==> admission && outcome is Invalid
            &&& r is Refuse <==> !admission && (outcome is Refused || outcome is Invalid || outcome is ConfirmedRetry)
        },
        Observation::Binding { id, purpose } => {
            let pair = id@.len() > 0 && visible(id@) && !(id@ =~= seq![46u8]) && !(id@ =~= seq![46u8, 46u8]);
            match purpose {
                Binding::Inspect => r == if pair { CheckToken } else { NoPair },
                Binding::Returning { endpoint } => {
                    &&& r is Unavailable <==> !endpoint
                    &&& r is PrepareReturn <==> endpoint && pair
                    &&& r is Invalid <==> endpoint && !pair
                },
                Binding::Created(token) => {
                    let good = token.is_some() && usable_token(token.unwrap());
                    let expiry = if token is Some { token->Some_0.expiry } else { None };
                    &&& r is NoPair <==> !pair || (good && expiry is Some && !expiry->Some_0)
                    &&& r is Reconcile <==> pair && !good
                    &&& r is CheckExpiry <==> pair && good && expiry is None
                    &&& r is Accept <==> pair && good && expiry is Some && expiry->Some_0
                },
            }
        },
        Observation::Offer { stored, owner, leased, valid, revision, generation } => {
            let candidate = stored is UsedUp && owner && !leased;
            let room = revision < 9_223_372_036_854_775_807 && generation < 9_223_372_036_854_775_807;
            &&& r is Insert <==> stored is Absent
            &&& r is Invalid <==> candidate && !valid
            &&& r is Replace <==> candidate && valid && room
            &&& r is Reconcile <==> stored is Working
                || (stored is UsedUp && (!owner || leased || (valid && !room)))
            &&& r is Replace ==> r == (Replace {
                revision: (revision + 1) as u64, generation: (generation + 1) as u64,
            })
        },
        Observation::Write { refused, uncertain } => {
            &&& r is Reconcile <==> refused
            &&& r is Pending <==> !refused && uncertain
            &&& r is WakeAndRead <==> !refused && !uncertain
        },
        Observation::Readback { offered, pending, read, owner, valid, stored } => {
            let fenced = pending.is_none() || !(pending.unwrap() is Unfenced);
            let reliable = fenced && read.is_some() && (read.unwrap() is Absent || (owner && valid));
            let ours = stored.is_some() && offered@ =~= stored.unwrap()@;
            let possible = match (pending, read) {
                (Some(SignInSubject::Current { incarnation, revision }), Some(RowState::Row { incarnation: now, revision: at })) =>
                    incarnation@ =~= now@ && at == revision,
                _ => pending is Some && pending->Some_0 is Absent,
            };
            &&& r is Unavailable <==> !reliable || (!ours && possible)
            &&& r is Keep <==> reliable && ours
            &&& r is GiveBack <==> reliable && !ours && !possible
        },
        Observation::Winner { owner, stored, incarnation, pair } => {
            &&& r is Unavailable <==> !owner || (stored.is_some() && !(stored.unwrap() is Working))
            &&& r is Accept <==> owner && stored == Some(StoredAccess::Working)
            &&& owner && stored.is_none() ==> r == (CheckAccess { wake: incarnation && pair })
        },
        Observation::Receipt { owner, lease } => {
            &&& r is Unavailable <==> !owner || (lease is Some && !lease->Some_0)
            &&& r is ReadDecoded <==> owner && lease.is_none()
            &&& owner && lease is Some && lease->Some_0 ==> r == (Read { status: "running", step: "verify_no_residue" })
        },
        Observation::Selection { rows, owner, id, key } => {
            let single = rows == Some(1) && owner is Some && owner->Some_0;
            &&& r is Unavailable <==> rows != Some(0) && (rows != Some(1) || owner.is_none())
            &&& r is InvalidOwner <==> rows == Some(1) && owner is Some && !owner->Some_0
            &&& r is Open <==> single && id
            &&& r is Invalid <==> single && !id && key
            &&& r is Done <==> rows == Some(0) || (single && !id && !key)
        },
        Observation::KeyRejected(name) => {
            let damaged = name@ =~= "InvalidEncoding"@ || name@ =~= "InconsistentComponents"@
                || name@ =~= "InvalidComponent"@ || name@ =~= "PublicKeyIsMissing"@
                || name@ =~= "VersionNotSupported"@ || name@ =~= "WrongAlgorithm"@
                || name@ =~= "TooSmall"@ || name@ =~= "TooLarge"@;
            r == if damaged { Invalid } else { Unavailable }
        },
        Observation::Return(status) => {
            &&& r is Delete <==> status is Found
            &&& r is Done <==> status is Missing || status is Attempted
            &&& r is Warn <==> status is Malformed
            &&& r is Unavailable <==> status is Unavailable
        },
    }
}

}
