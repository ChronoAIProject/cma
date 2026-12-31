pub mod checked_observation {
    pub use crate::observation::{Code, Observed};
    pub use crate::redaction::PublicValue;
    pub use crate::descriptor::Kind;
    pub use crate::observation_rules::{
        bundle_value, descriptor_protected, entry_refusal, folded_contains, folded_match_at, folded_suffix,
        hash_complete, in_effective_hash, mark_allowed, missing_public_projection, origin_fields,
        plan_observation_update, project_if_public, protect_descriptor, publish_value,
        registry_visibility, reject_conflict, row_redacted, scope_applies, select_row,
        state_fields, unresolved_public, ObservationUpdate, OriginFields, PublishedValue,
        RowSelection,
    };
    use crate::{BundleId, Mode, Origin, Reason, Scope, State};
    use vstd::prelude::*;

    verus! {

    pub open spec fn scope_rule(scope: Scope, mode: Mode, applies: bool) -> bool {
        applies == match mode {
            Mode::Execution => scope == Scope::Execution || scope == Scope::Serve,
            Mode::BackendFree => scope == Scope::BackendFree || scope == Scope::Serve,
            Mode::OperatorCommand => scope == Scope::OperatorCommand,
            Mode::Build => scope == Scope::Build,
        }
    }

    pub open spec fn entry_rule(owned: bool, valid: bool, refusal: Option<Code>) -> bool {
        refusal == if owned {
            if valid { None } else { Some(Code::InvalidDescriptor) }
        } else {
            Some(Code::Unregistered)
        }
    }

    pub open spec fn observed_value_equal(left: &PublicValue, right: &PublicValue) -> bool {
        match (left, right) {
            (PublicValue::Null, PublicValue::Null) => true,
            (PublicValue::Boolean(left), PublicValue::Boolean(right)) => left == right,
            (PublicValue::Text(left), PublicValue::Text(right)) => left@ == right@,
            (PublicValue::List(left), PublicValue::List(right)) =>
                left@.len() == right@.len()
                    && forall |index: int| 0 <= index < left@.len() ==>
                        (#[trigger] left@[index])@ == right@[index]@,
            _ => false,
        }
    }

    pub open spec fn same_observation(left: &Observed, right: &Observed) -> bool {
        &&& left.state == right.state
        &&& left.origin == right.origin
        &&& match (&left.value, &right.value) {
            (None, None) => true,
            (Some(left), Some(right)) => observed_value_equal(left, right),
            _ => false,
        }
    }

    pub open spec fn conflict_rule(
        pending: bool, stored: Option<&Observed>, offered: &Observed, reject: bool,
    ) -> bool {
        reject == (!pending && stored is Some && !same_observation(stored->Some_0, offered))
    }

    pub open spec fn observation_update_rule(
        pending: bool, stored: Option<&Observed>, observation: Observed,
        update: ObservationUpdate<Observed>,
    ) -> bool {
        let conflicts = !pending && stored is Some && !same_observation(stored->Some_0, &observation);
        &&& (update == ObservationUpdate::Report(Code::ConflictingObservation)) == conflicts
        &&& (update == ObservationUpdate::Store { pending: false, observation }) == !conflicts
    }

    pub open spec fn projection_rule(protected: bool, produced_value: bool, report: bool) -> bool {
        report == !(protected || produced_value)
    }

    pub open spec fn bundle_rule(protected: bool, value: Option<&'static str>) -> bool {
        optional_text(value, if protected { None } else { Some("[EXPANDED]") })
    }

    pub open spec fn mark_rule(effective: bool, deferred_matches: Option<bool>, allowed: bool) -> bool {
        allowed == (!effective && deferred_matches != Some(false))
    }

    pub open spec fn row_rule<T, R>(
        applies: bool,
        entry: Option<(bool, Option<T>)>,
        fallback: Option<R>,
        selection: RowSelection<T, R>,
    ) -> bool {
        let pending = entry is Some && entry->Some_0.0;
        let saved = entry is Some && entry->Some_0.1 is Some;
        let need_fallback = applies && !pending && !saved;
        match selection {
            RowSelection::OutsideScope => !applies,
            RowSelection::UnresolvedRead => applies && pending,
            RowSelection::Observed(value) => applies && !pending && saved
                && value == entry->Some_0.1->Some_0,
            RowSelection::Deferred(reason) => need_fallback && fallback == Some(reason),
            RowSelection::MissingObservation => need_fallback && fallback is None,
        }
    }

    pub open spec fn redaction_rule(
        protected: bool, effective: bool, has_value: bool, redacted: bool,
    ) -> bool {
        redacted == !(!protected && (!effective || has_value))
    }

    pub open spec fn published_value_rule<T>(
        protected: bool, effective: bool, value: Option<T>, output: (bool, PublishedValue<T>),
    ) -> bool {
        &&& output.0 == (protected || (effective && value is None))
        &&& match output.1 {
            PublishedValue::Redacted => protected || (effective && value is None),
            PublishedValue::Null => !protected && !effective && value is None,
            PublishedValue::Original(original) => !protected && value == Some(original),
        }
    }

    pub open spec fn effective_rule(
        effective: bool, redacted: bool, container: bool, include: bool,
    ) -> bool {
        include == (effective && !redacted && !container)
    }

    pub open spec fn visibility_rule(protected: bool, label: &'static str) -> bool {
        label@ == (if protected { "protected" } else { "public" })@
    }

    pub open spec fn unresolved_rule(
        protected: bool, deferred: bool, redacted: bool, include: bool,
    ) -> bool {
        include == (!protected && (deferred || redacted))
    }

    pub open spec fn completion_rule(
        unresolved_count: usize, error_count: usize, complete: bool,
    ) -> bool {
        complete == (unresolved_count == 0 && error_count == 0)
    }

    pub open spec fn protection_rule(
        explicit: bool, file_suffix: bool, sensitive_name: bool, protected: bool,
    ) -> bool {
        !protected == (!explicit && !file_suffix && !sensitive_name)
    }

    pub open spec fn sensitive_words() -> Seq<Seq<u8>> {
        seq![b"secret"@, b"token"@, b"key"@, b"credential"@, b"password"@, seq![112u8, 97, 115, 115, 119, 100],
             b"authorization"@, b"private"@, b"certificate"@]
    }

    pub open spec fn descriptor_protection_rule(kind: Kind, name: Seq<u8>, protected: bool) -> bool {
        let words = sensitive_words();
        protected == (kind == Kind::Protected
            || match_at(name, b"_file"@, name.len() - 5)
            || exists |i: int| 0 <= i < words.len()
                && #[trigger] folded_contains_rule(name, words[i], true))
    }

    pub open spec fn fold_ascii(byte: u8) -> u8 {
        if 65 <= byte <= 90 { (byte + 32) as u8 } else { byte }
    }

    pub open spec fn match_at(name: Seq<u8>, pattern: Seq<u8>, start: int) -> bool {
        &&& 0 <= start && start + pattern.len() <= name.len()
        &&& forall |i: int| 0 <= i < pattern.len() ==>
            fold_ascii(name[start + i]) == #[trigger] pattern[i]
    }

    pub open spec fn folded_match_rule(name: Seq<u8>, pattern: Seq<u8>, start: usize, matched: bool) -> bool {
        matched == match_at(name, pattern, start as int)
    }

    pub open spec fn folded_suffix_rule(name: Seq<u8>, pattern: Seq<u8>, matched: bool) -> bool {
        matched == match_at(name, pattern, name.len() - pattern.len())
    }

    pub open spec fn folded_contains_rule(name: Seq<u8>, pattern: Seq<u8>, matched: bool) -> bool {
        matched == (exists |i: int| 0 <= i <= name.len() && match_at(name, pattern, i))
    }

    #[verifier::prophetic]
    pub open spec fn projection_available<T, F: FnOnce() -> Option<T>>(
        protected: bool, projector: F,
    ) -> bool {
        protected || projector.requires(())
    }

    #[verifier::prophetic]
    pub open spec fn projection_result<T, F: FnOnce() -> Option<T>>(
        protected: bool, projector: F, result: Option<T>,
    ) -> bool {
        if protected {
            result is None
        } else {
            projector.ensures((), result)
        }
    }

    pub open spec fn optional_text(actual: Option<&str>, expected: Option<&str>) -> bool {
        match (actual, expected) {
            (Some(actual), Some(expected)) => actual@ == expected@,
            (None, None) => true,
            _ => false,
        }
    }

    pub open spec fn origin_fields_rule(origin: Option<Origin>, fields: OriginFields) -> bool {
        let source = match origin {
            None => None,
            Some(Origin::Default | Origin::Derived) => Some("default"),
            Some(Origin::Env | Origin::SecretFile) => Some("env"),
            Some(Origin::FeatureBundle(_)) => Some("feature_bundle"),
            Some(Origin::StandaloneOverride(_)) => Some("standalone_override"),
        };
        let bundle_id = match origin {
            Some(Origin::FeatureBundle(id) | Origin::StandaloneOverride(id)) => Some(id),
            _ => None,
        };
        let (bundle_route, bundle) = match bundle_id {
            None => (None, None),
            Some(BundleId::FeatureSwitches) =>
                (Some("feature_switches"), Some("CHRONO_FEATURE_SWITCHES")),
            Some(BundleId::RepositoryRuntimeImages) =>
                (Some("repository_runtime_images"), Some("CHRONO_REPOSITORY_RUNTIME_IMAGES")),
        };
        let via = match origin {
            Some(Origin::Derived) => Some("derived"),
            Some(Origin::SecretFile) => Some("secret_file"),
            _ => bundle_route,
        };
        optional_text(fields.source, source) && optional_text(fields.via, via)
            && optional_text(fields.bundle, bundle)
    }

    pub open spec fn state_fields_rule(state: State, fields: (&str, Option<Reason>)) -> bool {
        let reason = match state {
            State::Effective => None,
            State::NotApplicable(reason) | State::IgnoredCompat(reason) | State::Deferred(reason) =>
                Some(reason),
        };
        let expected = match state {
            State::Effective => "effective",
            State::NotApplicable(_) => "not_applicable",
            State::IgnoredCompat(_) => "ignored_compat",
            State::Deferred(_) => "deferred",
        };
        fields.0@ == expected@ && fields.1 == reason
    }

    }
}
