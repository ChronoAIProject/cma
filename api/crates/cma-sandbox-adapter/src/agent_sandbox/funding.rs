//! Native expiry is a provider control-plane fence, independent of CMA liveness.

use super::funding_policy::{
    funding_confirmation, funding_policy_admission, funding_renewal, funding_retains_home,
    funding_window, FundingRenewal, RETAIN_HOME,
};
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::{json, Value};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub struct FundedDeadline {
    until: i64,
    value: String,
}

impl FundedDeadline {
    // formal: no decision — Borrow the exact provider timestamp.
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

#[derive(Debug)]
pub enum FundingError {
    Rejected(&'static str),
    Provider(kube::Error),
}

type Result<T> = std::result::Result<T, FundingError>;

// formal: blocked — Use the live manager clock to qualify and format a bounded deadline. | Rust SystemTime and time OffsetDateTime | Apply funding_window to the original time and target before conversion or formatting. | native_funding::funding_does_not_format_expired_or_unbounded_deadlines
pub fn deadline(until: u64) -> Result<FundedDeadline> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if !funding_window(now, until) {
        return Err(FundingError::Rejected(
            "funded deadline is expired or exceeds finite coverage",
        ));
    }
    let until =
        i64::try_from(until).map_err(|_| FundingError::Rejected("funded deadline overflow"))?;
    let value = OffsetDateTime::from_unix_timestamp(until)
        .map_err(|_| FundingError::Rejected("funded deadline is invalid"))?
        .format(&Rfc3339)
        .map_err(|_| FundingError::Rejected("funded deadline is invalid"))?;
    Ok(FundedDeadline { until, value })
}

// formal: blocked — Set the qualified deadline and retention policy only when funding applies. | Serde JSON field write | Project the original optional deadline, qualify before changing either field, and set both Sandbox fields. | native_funding::funding_does_not_format_expired_or_unbounded_deadlines
pub fn apply(spec: &mut Value, until: Option<u64>) -> Result<()> {
    if let Some(until) = until {
        spec["shutdownTime"] = json!(deadline(until)?.as_str());
        spec["shutdownPolicy"] = json!(RETAIN_HOME);
    }
    Ok(())
}

// formal: blocked — Renew the observed funded provider object under its UID and resource version. | Kube patch, Serde JSON and time parsing | Use the actual policy, old expiry and live clock. Do not patch expired or already-covered objects. Confirm the returned UID, exact timestamp and retained policy. | native_funding::funding_renewal_preserves_the_observed_fence
pub async fn set_funded_deadline(
    sandboxes: &Api<DynamicObject>,
    actual: &DynamicObject,
    deadline: &FundedDeadline,
) -> Result<()> {
    let spec = &actual.data["spec"];
    let policy = spec["shutdownPolicy"].as_str();
    if !funding_policy_admission(policy, spec["shutdownPolicy"].is_null()) {
        return Err(FundingError::Rejected(
            "funded runtime shutdown policy changed",
        ));
    }
    if !spec["shutdownTime"].is_null() {
        let old = spec["shutdownTime"]
            .as_str()
            .ok_or(FundingError::Rejected("runtime expiry is invalid"))?;
        let old = OffsetDateTime::parse(old, &Rfc3339)
            .map_err(|_| FundingError::Rejected("runtime expiry is invalid"))?;
        if !funding_retains_home(policy) {
            return Err(FundingError::Rejected(
                "funded runtime shutdown policy is absent",
            ));
        }
        match funding_renewal(
            old.unix_timestamp(),
            OffsetDateTime::now_utc().unix_timestamp(),
            deadline.until,
        ) {
            FundingRenewal::Expired => {
                return Err(FundingError::Rejected(
                    "expired runtime generation cannot be extended",
                ));
            }
            FundingRenewal::AlreadyCovered => return Ok(()),
            FundingRenewal::Extend => {}
        }
    }

    let patch = json!({
        "metadata": {"uid": actual.uid(), "resourceVersion": actual.resource_version()},
        "spec": {"shutdownTime": deadline.as_str(), "shutdownPolicy": RETAIN_HOME},
    });
    let updated = sandboxes
        .patch(
            &actual.name_any(),
            &PatchParams::default(),
            &Patch::Merge(patch),
        )
        .await
        .map_err(FundingError::Provider)?;
    if !funding_confirmation(
        actual.metadata.uid.as_deref(),
        updated.metadata.uid.as_deref(),
        deadline.as_str(),
        updated.data["spec"]["shutdownTime"].as_str(),
        updated.data["spec"]["shutdownPolicy"].as_str(),
    ) {
        return Err(FundingError::Rejected(
            "provider did not confirm the funded deadline",
        ));
    }
    Ok(())
}
