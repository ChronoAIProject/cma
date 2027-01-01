verus! {
    pub open spec fn known_caller_rule(valid: bool, subject: Option<&str>, known: bool) -> bool {
        known <==> valid && subject is Some
    }

    pub open spec fn submission_interface_rule(caller: Caller, interface: Interface, allowed: bool) -> bool {
        allowed <==> (caller is DelegatedApi ==> interface is Api)
    }

    pub open spec fn same_interface_rule(saved: Interface, asked: Interface, same: bool) -> bool {
        same <==> saved == asked
    }

    pub open spec fn lookup_custody_rule(credential: Credential, custody: Custody) -> bool {
        custody is Receipt <==> credential is Independent
    }

    pub open spec fn send_now_credential_rule(credential: Credential, offered: bool) -> bool {
        offered <==> !(credential is Delegated || credential is Binding || credential is RequestBoundRead)
    }

    pub open spec fn receipt_credential_rule(credential: Credential, allowed: bool) -> bool {
        allowed <==> credential is Retained || credential is Delegated || credential is Independent
    }

    pub open spec fn rechecks_authority_last_rule(credential: Credential, last: bool) -> bool {
        last <==> credential is Independent
    }

    pub open spec fn read_end_rule(credential: Option<u128>, read: u128, end: ReadEnd) -> bool {
        match end {
            ReadEnd::Expired => credential == Some(0u128),
            ReadEnd::Late => credential != Some(0u128) && read == 0,
            ReadEnd::InTime => credential != Some(0u128) && read != 0,
        }
    }

    pub open spec fn first_end_rule(ends: Ends, first: FirstEnd) -> bool {
        match first {
            FirstEnd::Open => ends is Open,
            FirstEnd::Left => ends is Left || (ends matches Ends::Both { left_after_right } && left_after_right == 0),
            FirstEnd::Right => ends is Right || (ends matches Ends::Both { left_after_right } && left_after_right > 0),
        }
    }

    pub open spec fn observed_revision_rule(revision: Option<u64>, valid: bool) -> bool {
        valid <==> revision != Some(0u64)
    }

    pub open spec fn offered_model_rule(requested: Option<&str>, selected: Option<&str>, offered: bool) -> bool {
        offered <==> (requested matches Some(asked) ==> selected matches Some(current) && asked@ == current@)
    }
}
