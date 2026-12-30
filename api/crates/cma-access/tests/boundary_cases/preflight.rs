use std::sync::{Arc, Mutex};

use cma_access::{
    preflight::{
        CapacityRecoveryDisposition, CapacityRecoveryPreflight, CapacityRecoveryPreflightService,
        PreflightAccess,
    },
    CallerContext,
};
use cma_types::{
    resource_access::{
        AccessPurpose, CredentialContext, CredentialSource, ResourceActor, ResourceCapability,
        ResourceTarget,
    },
    AgentId, Authorization, Caller, SubjectId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Opening,
    Evidence,
    Final,
}

struct Access {
    refusal: Option<Refusal>,
    reads: Mutex<Vec<&'static str>>,
}

struct Evidence {
    agent_id: AgentId,
    refusal: Option<Refusal>,
}

#[async_trait::async_trait]
impl PreflightAccess for Access {
    type Authorized = Option<Refusal>;
    type Evidence = Evidence;
    type Error = Refusal;

    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authorized, Self::Error> {
        assert_eq!(caller.subject, SubjectId::new("owner"));
        assert_eq!(
            *target,
            ResourceTarget::Agent {
                agent_id: AgentId("agent".into())
            }
        );
        assert_eq!(capability, ResourceCapability::OperateAgent);
        self.reads.lock().unwrap().push("opening");
        if self.refusal == Some(Refusal::Opening) {
            return Err(Refusal::Opening);
        }
        Ok(self.refusal)
    }

    async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<Self::Authorized, Self::Error> {
        self.reads.lock().unwrap().push("supplied custody");
        assert_eq!(context.caller.subject, SubjectId::new("owner"));
        assert_eq!(context.credential.credential_id, "retained-credential");
        assert_eq!(credential, Some("request-custody"));
        assert_eq!(
            *target,
            ResourceTarget::Agent {
                agent_id: AgentId("agent".into())
            }
        );
        assert_eq!(capability, ResourceCapability::OperateAgent);
        assert!(matches!(purpose, AccessPurpose::Read));
        if self.refusal == Some(Refusal::Opening) {
            return Err(Refusal::Opening);
        }
        Ok(self.refusal)
    }

    async fn current_evidence(
        &self,
        authorized: &Self::Authorized,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Evidence, Self::Error> {
        self.reads.lock().unwrap().push("evidence");
        assert_eq!(capability, ResourceCapability::OperateAgent);
        let ResourceTarget::Agent { agent_id } = target else {
            panic!("expected exact Agent")
        };
        Ok(Evidence {
            agent_id: agent_id.clone(),
            refusal: *authorized,
        })
    }

    fn classify(evidence: Self::Evidence) -> Result<CapacityRecoveryPreflight, Self::Error> {
        if evidence.refusal == Some(Refusal::Evidence) {
            return Err(Refusal::Evidence);
        }
        Ok(CapacityRecoveryPreflight {
            agent_id: evidence.agent_id,
            disposition: CapacityRecoveryDisposition::EvidenceRequired,
            observed_revision: 47,
            through_seq: 501,
            evaluated_at: "2026-01-01T00:00:00Z".into(),
        })
    }

    fn require(
        authorized: &Self::Authorized,
        capability: ResourceCapability,
    ) -> Result<(), Self::Error> {
        assert_eq!(capability, ResourceCapability::OperateAgent);
        assert_ne!(*authorized, Some(Refusal::Evidence));
        if *authorized == Some(Refusal::Final) {
            return Err(Refusal::Final);
        }
        Ok(())
    }
}

#[tokio::test]
async fn preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields() {
    let caller = Caller::new(SubjectId::new("owner"), Authorization::none());
    let id = AgentId("agent".into());
    for (refusal, reads) in [
        (Some(Refusal::Opening), vec!["opening"]),
        (Some(Refusal::Evidence), vec!["opening", "evidence"]),
        (Some(Refusal::Final), vec!["opening", "evidence"]),
        (None, vec!["opening", "evidence"]),
    ] {
        let access = Arc::new(Access {
            refusal,
            reads: Mutex::new(vec![]),
        });
        let service = CapacityRecoveryPreflightService::new(access.clone());
        let result = service.read(&caller, &id).await;
        assert_eq!(*access.reads.lock().unwrap(), reads);
        if let Some(refusal) = refusal {
            assert_eq!(result.unwrap_err(), refusal);
        } else {
            assert_eq!(
                serde_json::to_value(result.unwrap()).unwrap(),
                serde_json::json!({
                    "agent_id": "agent",
                    "disposition": "evidence_required",
                    "observed_revision": 47,
                    "through_seq": 501,
                    "evaluated_at": "2026-01-01T00:00:00Z",
                })
            );
        }
    }
}

#[tokio::test]
async fn preflight_forwards_request_custody_and_refuses_before_reading_evidence() {
    let subject = SubjectId::new("owner");
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            issuer: "issuer".into(),
            subject: subject.clone(),
            credential_id: "retained-credential".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    };
    let id = AgentId("agent".into());
    for (refusal, reads) in [
        (Refusal::Opening, vec!["supplied custody"]),
        (Refusal::Final, vec!["supplied custody", "evidence"]),
    ] {
        let access = Arc::new(Access {
            refusal: Some(refusal),
            reads: Mutex::new(vec![]),
        });
        let service = CapacityRecoveryPreflightService::new(access.clone());
        assert_eq!(
            service
                .read_authorized(&context, Some("request-custody"), &id)
                .await,
            Err(refusal)
        );
        assert_eq!(*access.reads.lock().unwrap(), reads);
    }
}
