//! Process-local audit age is only a reason to do more verification.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use layer2_core::{sandbox::Agent, AgentId};

use rules::{audit_fresh, audit_recent, audits_full, oldest_audit, AuditedAgent};

pub mod rules;
pub mod telemetry;

// Approved integrity contract: audit on the next retry at one hour, never an
// operator-tunable interval. Restart and eviction require the first audit again.
#[derive(Default)]
pub struct RetryAudits(Mutex<HashMap<AgentId, Audit>>);

struct Audit {
    creation_key: String,
    fingerprint: String,
    at: Instant,
}

impl RetryAudits {
    // formal: core — Compare the recorded incarnation and age with the current Agent. | process clock and mutex | Read the recorded audit and its age under the lock. | agent_worker_transaction::retry_audit::rules::audit_recent
    pub fn recent(&self, agent: &Agent) -> bool {
        let audits = self.0.lock().expect("retry audit lock poisoned");
        audit_recent(
            audits.get(&agent.id).map(|audit| {
                let audited = AuditedAgent {
                    creation_key: &audit.creation_key,
                    fingerprint: &audit.fingerprint,
                };
                (audited, audit.at.elapsed().as_nanos())
            }),
            AuditedAgent {
                creation_key: &agent.creation_key,
                fingerprint: &agent.creation_fingerprint,
            },
        )
    }

    // formal: core — Drop expired audits, then one oldest audit, only when the map is full. | process clock and mutex | Check the size and the freshness of each audit under the lock before the eviction. | agent_worker_transaction::retry_audit::rules::oldest_audit
    pub fn record(&self, agent: &Agent, at: Instant) {
        let mut audits = self.0.lock().expect("retry audit lock poisoned");
        if audits_full(audits.len()) {
            // Eviction can only cause an additional complete audit.
            audits.retain(|_, audit| audit_fresh(audit.at.elapsed().as_nanos()));
            if audits_full(audits.len()) {
                let now = Instant::now();
                let (ids, ages): (Vec<_>, Vec<_>) = audits
                    .iter()
                    .map(|(id, audit)| (id.clone(), now.duration_since(audit.at).as_nanos()))
                    .unzip();
                if let Some(oldest) = oldest_audit(&ages) {
                    audits.remove(&ids[oldest]);
                }
            }
        }
        audits.insert(
            agent.id.clone(),
            Audit {
                creation_key: agent.creation_key.clone(),
                fingerprint: agent.creation_fingerprint.clone(),
                at,
            },
        );
    }
}
