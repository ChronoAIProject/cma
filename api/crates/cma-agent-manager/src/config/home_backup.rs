//! Capture configuration is parsed even while its writer is disabled.

use crate::domain_config_decision::nonempty_setting;
use crate::scalar_config_decision::{backup_limit_width, optional_unsigned_setting};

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
    // formal: core — Read settings in order and apply the proved limit width before the backup validation. | scalar_config_decision::backup_limit_width
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
        enabled: bool,
    ) -> Result<Self, String> {
        let class = lookup("CHRONO_HOME_BACKUP_SNAPSHOT_CLASS")?;
        let configured = Self {
            snapshot_class: nonempty_setting(class.as_deref()).map(str::to_owned),
            interval_seconds: number(lookup, "CHRONO_HOME_BACKUP_INTERVAL_SECONDS", 1800)?,
            max_in_flight: backup_limit_width(number(lookup, "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT", 2)?)
                .ok_or_else(|| "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT must be in 1..=65535".to_string())?,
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

// formal: core — Apply the default and exact no-plus unsigned grammar to the original setting. | scalar_config_decision::optional_unsigned_setting
fn number(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: u64,
) -> Result<u64, String> {
    let value = lookup(key)?;
    optional_unsigned_setting(value.as_deref().map(str::as_bytes), default, 0, u64::MAX)
        .ok_or_else(|| format!("{key} must be an unsigned integer"))
}

// formal: core — Pass the UTF-8 bytes of the configured subdomain to its validator. | config::home_backup_subdomain::valid_dns_subdomain
fn dns_subdomain(value: &str) -> bool {
    super::home_backup_subdomain::valid_dns_subdomain(value.as_bytes())
}

// RFC 1035 §2.3.4: a DNS wire label contains at most 63 octets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const DNS_LABEL_MAX_BYTES: usize = 63;

// Rule — A DNS label has one to 63 lowercase ASCII letters, decimal digits or hyphens, with alphanumeric ends.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures dns_label_rule(label@, accepted)))]
pub fn valid_dns_label(label: &[u8]) -> bool {
    let len = label.len();
    if len == 0 || len > DNS_LABEL_MAX_BYTES {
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
