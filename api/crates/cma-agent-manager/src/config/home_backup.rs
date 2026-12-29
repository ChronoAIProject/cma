//! Capture configuration is parsed even while its writer is disabled.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_backup_spec.rs");

#[derive(Clone, Debug)]
pub struct HomeBackupConfig {
    pub snapshot_class: Option<String>,
    pub interval_seconds: u64,
    pub max_in_flight: u16,
}

impl HomeBackupConfig {
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
        enabled: bool,
    ) -> Result<Self, String> {
        let configured = Self {
            snapshot_class: lookup("CHRONO_HOME_BACKUP_SNAPSHOT_CLASS")?
                .filter(|value| !value.is_empty()),
            interval_seconds: number(lookup, "CHRONO_HOME_BACKUP_INTERVAL_SECONDS", 1800)?,
            max_in_flight: u16::try_from(number(lookup, "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT", 2)?)
                .map_err(|_| "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT must be in 1..=65535".to_string())?,
        };
        configured.validate(enabled)?;
        Ok(configured)
    }

    // formal: core — Classify the optional DNS name, then report the first backup validation refusal. | config::home_backup::backup_refusal
    fn validate(&self, enabled: bool) -> Result<(), String> {
        let class_valid = self.snapshot_class.as_deref().map(dns_subdomain);
        match backup_refusal(
            class_valid,
            enabled,
            self.interval_seconds,
            self.max_in_flight,
        ) {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(()),
        }
    }
}

// Rule — Check present class syntax, required class, interval and concurrency, then refuse the disabled capture writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_rule(class_valid, enabled, interval, max_in_flight, result)))]
pub fn backup_refusal(
    class_valid: Option<bool>,
    enabled: bool,
    interval: u64,
    max_in_flight: u16,
) -> Option<&'static str> {
    if matches!(class_valid, Some(false)) {
        Some("CHRONO_HOME_BACKUP_SNAPSHOT_CLASS must be a DNS subdomain")
    } else if enabled && class_valid.is_none() {
        Some("CHRONO_HOME_BACKUP_SNAPSHOT_CLASS is required when home backup is enabled")
    } else if interval == 0 || interval > 1800 {
        Some("CHRONO_HOME_BACKUP_INTERVAL_SECONDS must be in 1..=1800")
    } else if max_in_flight == 0 {
        Some("CHRONO_HOME_BACKUP_MAX_IN_FLIGHT must be in 1..=65535")
    } else if enabled {
        Some("CHRONO_HOME_BACKUP_ENABLED requires a qualified capture and recovery worker; capture foundation cannot be enabled")
    } else {
        None
    }
}

fn number(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: u64,
) -> Result<u64, String> {
    let Some(value) = lookup(key)? else {
        return Ok(default);
    };
    let invalid = || format!("{key} must be an unsigned integer");
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

// formal: core — Apply the DNS label rule to every label in a bounded subdomain. | config::home_backup::valid_dns_label
fn dns_subdomain(value: &str) -> bool {
    if value.len() > 253 {
        return false;
    }
    for label in value.split('.') {
        if !valid_dns_label(label.as_bytes()) {
            return false;
        }
    }
    true
}

// Rule — A DNS label has one to 63 lowercase ASCII letters, decimal digits or hyphens, with alphanumeric ends.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures dns_label_rule(label@, accepted)))]
pub fn valid_dns_label(label: &[u8]) -> bool {
    let len = label.len();
    if len == 0 || len > 63 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= len, len == label.len(), 1 <= len <= 63,
            forall|position: int| 0 <= position < index
                ==> (label_alnum(#[trigger] label@[position])
                    || (0 < position < len as int - 1 && label@[position] == b'-')),
        decreases len - index
    ))]
    while index < len {
        let byte = label[index];
        let alnum = matches!(byte, b'a'..=b'z' | b'0'..=b'9');
        if !(alnum || (byte == b'-' && index > 0 && index + 1 < len)) {
            return false;
        }
        index += 1;
    }
    true
}
