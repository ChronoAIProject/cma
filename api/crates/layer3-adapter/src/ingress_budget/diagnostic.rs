use std::{fmt, future::Future};

use super::{
    AdmissionRefusal, AdmittedError, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope, OwnedWork,
};
use crate::AdapterError;
use cma_sandbox_contract::error::scope_diagnostic_formatter;

#[derive(Debug, thiserror::Error)]
pub(crate) enum OperationError {
    #[error(transparent)]
    Local(#[from] AdapterError),
    #[error(transparent)]
    Source(#[from] AdmittedError),
}

struct Context {
    scope: IngressWorkScope,
    policy: IngressOwnershipPolicy,
    class: IngressClass,
}

tokio::task_local! {
    static CURRENT: Context;
}

pub(crate) fn scope_entry_plan() -> Result<AllocationPlan, AdmissionRefusal> {
    AllocationPlan::checked(
        "diagnostic work scope",
        &[super::sizing::shared_allocation_bytes::<
            super::ReservationBundle,
        >()],
    )
}

impl<F: Future<Output = bool>> OwnedWork<F> {
    /// A boolean result cannot retain a heap-owning error beyond the operation.
    /// Keep diagnostic text admitted while polling without an unused error Arc.
    pub(crate) async fn resolve_diagnostic_bool(
        self,
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
    ) -> Result<bool, AdmissionRefusal> {
        if !self.belongs_to(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "diagnostic operation ownership",
            });
        }
        let context = Context {
            scope: self.work_scope().expect("validated operation owner"),
            policy: policy.clone(),
            class,
        };
        Ok(*scope_diagnostic_formatter(
            format_current_diagnostic,
            CURRENT.scope(context, self.resolve()),
        )
        .await)
    }
}

impl<F, T> OwnedWork<F>
where
    F: Future<Output = crate::Result<T>>,
{
    /// Install diagnostic admission while polling this owned operation. Detached
    /// tasks must install their own context; task locals are not inherited.
    /// The work plan must cover its other allocations and returned payloads;
    /// wrapping an already allocated error does not establish pre-admission.
    pub async fn resolve_admitted_result(
        self,
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
    ) -> Result<OwnedWork<T>, AdmittedError> {
        self.map(|future| async move { future.await.map_err(OperationError::Local) })
            .resolve_source_result(policy, class)
            .await
    }
}

impl<F> OwnedWork<F> {
    /// Local allocations belong to this scope; source errors already carry
    /// their own custody. Both must survive the final result's consumers.
    pub(crate) async fn resolve_source_result<T>(
        self,
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
    ) -> Result<OwnedWork<T>, AdmittedError>
    where
        F: Future<Output = Result<T, OperationError>>,
    {
        if !self.belongs_to(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "diagnostic operation ownership",
            }
            .into());
        }
        let scope = self.work_scope().expect("validated operation owner");
        // The existing scope already owns its reservation Arc. The returned
        // error can add one payload Arc, including counters and alignment.
        scope.admit_extra(
            policy,
            class,
            AllocationPlan::checked(
                "runtime error owner",
                &[size_of::<AdapterError>() + 2 * size_of::<usize>() + align_of::<AdapterError>()],
            )?,
        )?;
        let context = Context {
            scope,
            policy: policy.clone(),
            class,
        };
        let result = scope_diagnostic_formatter(
            format_current_diagnostic,
            CURRENT.scope(context, self.resolve()),
        )
        .await;
        match result.transpose() {
            Ok(value) => Ok(value),
            Err(error) => match error
                .map(|error| match error {
                    OperationError::Local(error) => Ok(error),
                    OperationError::Source(error) => Err(error),
                })
                .transpose()
            {
                Ok(local) => Err(local.into_shared_admitted()?.into()),
                Err(source) => {
                    let source = source.into_admitted_error();
                    if !source.belongs_to(policy) {
                        return Err(AdmissionRefusal::InvalidPlan {
                            phase: "diagnostic source error ownership",
                        }
                        .into());
                    }
                    Err(source)
                }
            },
        }
    }
}

/// Call only with borrowed built-in/JSON values: arbitrary Display callbacks can
/// allocate during the counting pass. This preserves each legacy error category.
pub(crate) fn make(
    category: fn(String) -> AdapterError,
    detail: fmt::Arguments<'_>,
) -> AdapterError {
    match format_detail(detail) {
        Ok(detail) => category(detail),
        Err(AdmissionRefusal::AtCapacity { .. }) => AdapterError::AtCapacity(String::new()),
        Err(AdmissionRefusal::InvalidPlan { .. }) => AdapterError::Rejected(String::new()),
    }
}

/// An established outcome (including uncertain writes) cannot become a different
/// category because its diagnostic was refused. Never fall back to remote text
/// at a redaction boundary; an empty diagnostic preserves only the outcome.
pub(crate) fn make_preserving_category(
    category: fn(String) -> AdapterError,
    detail: fmt::Arguments<'_>,
) -> AdapterError {
    category(format_detail(detail).unwrap_or_default())
}

/// Fixed runtime failures keep their category even when text cannot be admitted.
pub(crate) fn text(detail: &'static str) -> String {
    match CURRENT.try_with(|context| format_admitted(context, format_args!("{detail}"))) {
        Ok(result) => result.unwrap_or_default(),
        Err(_) => detail.to_owned(),
    }
}

// formal: blocked — Return only text admitted by the active diagnostic context. | Tokio task-local and Rust formatting | Reuse the original reservation and return no text on refusal. | ingress_budget::diagnostic::context_tests::context_pressure_preserves_the_original_runtime_category_and_detail
fn format_current_diagnostic(detail: fmt::Arguments<'_>) -> Option<String> {
    CURRENT
        .try_with(|context| format_admitted(context, detail).ok())
        .ok()
        .flatten()
}

fn format_detail(detail: fmt::Arguments<'_>) -> Result<String, AdmissionRefusal> {
    CURRENT
        .try_with(|context| format_admitted(context, detail))
        .unwrap_or_else(|_| Ok(fmt::format(detail)))
}

fn format_admitted(
    context: &Context,
    detail: fmt::Arguments<'_>,
) -> Result<String, AdmissionRefusal> {
    let invalid = || AdmissionRefusal::InvalidPlan {
        phase: "runtime diagnostic formatting",
    };
    let mut length = Length(0);
    fmt::write(&mut length, detail).map_err(|_| invalid())?;
    context.scope.admit_extra(
        &context.policy,
        context.class,
        AllocationPlan::checked("runtime diagnostic formatting", &[length.0])?,
    )?;
    let mut output = FixedText(String::with_capacity(length.0));
    fmt::write(&mut output, detail).map_err(|_| invalid())?;
    Ok(output.0)
}

struct Length(usize);

impl fmt::Write for Length {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self.0.checked_add(text.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

struct FixedText(String);

impl fmt::Write for FixedText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > self.0.capacity() - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

#[cfg(test)]
#[path = "diagnostic_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "diagnostic_context_tests.rs"]
mod context_tests;

#[cfg(test)]
#[path = "diagnostic_source_tests.rs"]
mod source_tests;

#[cfg(test)]
#[path = "diagnostic_bool_tests.rs"]
mod bool_tests;
