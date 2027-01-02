use cma_types::clock::utc_text_result;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn desktop_lease_authority_rule(
        runtime: Option<&str>, boot: Option<Option<&str>>, epoch: Option<i64>,
        issued: Option<i64>, expires: Option<i64>, result: Option<RetainedAuthority>,
    ) -> bool {
        let complete = runtime is Some && boot is Some && issued is Some && expires is Some
            && (epoch matches Some(n) && n >= 0);
        &&& (result is Some) <==> complete
        &&& (result matches Some(fields) ==> (
            runtime == Some(fields.runtime) && boot == Some(fields.boot)
            && epoch == Some(fields.epoch as i64) && fields.epoch <= i64::MAX as u64
            && issued == Some(fields.issued) && expires == Some(fields.expires)
        ))
    }

    pub open spec fn desktop_identity_rule(
        expected: &str, parent: Option<&str>, session: Option<&str>, valid: bool,
    ) -> bool {
        let name_valid = session matches Some(name)
            && name.spec_bytes().len() <= 128
            && (exists|i: int| 0 <= i < name@.len() && !(#[trigger] name@[i]).is_whitespace());
        valid == ((parent matches Some(id) && id@ == expected@) && name_valid)
    }

    pub open spec fn desktop_scan_row_rule(seen: i64, result: Option<i64>) -> bool {
        let position = seen as int + 1;
        &&& ((result is None) <==> position > 64)
        &&& (result matches Some(next) ==> next as int == position)
    }

    pub open spec fn desktop_lease_shape_from_fields_rule(
        version: ObservedVersion, current: i64, stored: Option<i32>, fields: Seq<bool>, shape: LeaseShape,
    ) -> bool {
        let exclusive = exists |i: int| 0 <= i < fields.len() && #[trigger] fields[i];
        desktop_lease_shape_rule(version, current, stored, exclusive, shape)
    }

    pub open spec fn desktop_lease_shape_rule(
        version: ObservedVersion, current: i64, stored_fields: Option<i32>,
        exclusive: bool, shape: LeaseShape,
    ) -> bool {
        let known = version == ObservedVersion::Integer(current);
        let old_record = version == ObservedVersion::Missing && stored_fields == Some(3);
        &&& ((shape is Exclusive) <==> (known && exclusive))
        &&& ((shape is Legacy) <==> (!exclusive && (known || old_record)))
    }

    pub open spec fn desktop_lease_expiry_rule(
        expiry: i64, observed_at: i64, database_now: i64,
        authority: Option<(i64, i64)>, result: Option<bool>,
    ) -> bool {
        let coherent = match authority {
            None => true,
            Some((issued_at, expires_at)) => expires_at == expiry && issued_at <= database_now,
        };
        if coherent {
            result == Some(expiry <= observed_at && expiry <= database_now)
        } else {
            result is None
        }
    }

    pub open spec fn desktop_lease_milliseconds_rule(seconds: u64, result: Option<i64>) -> bool {
        let millis = seconds as int * 1000;
        &&& ((result is None) <==> millis > i64::MAX)
        &&& (result matches Some(value) ==> value as int == millis)
    }

    pub open spec fn desktop_lease_clear_rule<T>(refusal: Option<T>, clear: bool) -> bool {
        clear == (refusal is None)
    }

    pub open spec fn desktop_evidence_clock_rule(stamp: &str, result: Option<i64>) -> bool {
        &&& ((result is None) <==> utc_text_result(stamp, None))
        &&& (result matches Some(millis) ==> (millis >= 0 && millis % 1000 == 0
            && utc_text_result(stamp, Some(millis as u64 / 1000))))
    }

    #[verifier::prophetic]
    pub open spec fn desktop_query_readiness_rule<E, F: FnOnce() -> bool>(
        clock: Option<i64>, local_session: F, invalid_clock: E, open_session: E, result: Result<i64, E>,
    ) -> bool {
        match clock {
            None => result == Err(invalid_clock),
            Some(now) => exists |open: bool| #[trigger] local_session.ensures((), open)
                && if open { result == Err(open_session) } else { result == Ok(now) },
        }
    }

    pub open spec fn desktop_row_refusal_rule<E>(
        expired: Option<bool>, live: E, unclear: E, result: Option<E>,
    ) -> bool {
        &&& ((result is None) <==> expired == Some(true))
        &&& (expired == Some(false) ==> result == Some(live))
        &&& (expired is None ==> result == Some(unclear))
    }

    #[verifier::prophetic]
    pub open spec fn desktop_query_session_answer<R: FnOnce() -> bool>(
        clock: Option<i64>, local_session: R,
    ) -> bool {
        clock.is_some() ==> {
            &&& local_session.requires(())
            &&& exists |answer: bool| #[trigger] local_session.ensures((), answer)
            &&& forall |first: bool, second: bool|
                #[trigger] local_session.ensures((), first) && #[trigger] local_session.ensures((), second)
                    ==> first == second
        }
    }
}
