use std::sync::Mutex;

use cma_auth::SecretValue;
use cma_sandbox_ops::agent_skills::{
    authority::{scoped_bearer, OrnnCredentialRead},
    AgentSkillResolutionError,
};
use cma_sandbox_ops::credential_material::{CredentialError, CredentialMaterial};
use layer2_core::{SandboxId, ServiceId};

struct RecordingReader {
    reads: Mutex<Vec<(SandboxId, u64)>>,
    reply: Result<Option<CredentialMaterial>, CredentialError>,
}

#[async_trait::async_trait]
impl OrnnCredentialRead for RecordingReader {
    async fn read_material(
        &self,
        sandbox: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        self.reads
            .lock()
            .unwrap()
            .push((sandbox.clone(), generation));
        self.reply.clone()
    }
}

#[tokio::test]
async fn scoped_credential_read_preserves_generation_and_precedence() {
    use AgentSkillResolutionError::{Invalid, Unavailable};

    let (mut sandbox, _) = super::runtime_authority_fixture();
    let authority = sandbox.credential.current.clone().unwrap();
    let material = CredentialMaterial {
        source: sandbox.credential.source.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: authority.clone(),
        value: SecretValue::new(" fixture credential ".into()),
        github_route: None,
    };
    let reader = RecordingReader {
        reads: Mutex::new(Vec::new()),
        reply: Ok(Some(material.clone())),
    };
    sandbox.credential.reaches = vec![ServiceId::new("ornn-api-preview")];
    assert!(scoped_bearer(None, &sandbox).await.unwrap().is_none());
    let invalid_scope =
        Invalid("skill reference 0: sandbox has no valid admitted Ornn credential scope".into());
    assert_eq!(
        scoped_bearer(Some(&reader), &sandbox).await.unwrap_err(),
        invalid_scope
    );

    sandbox.credential.reaches.push(ServiceId::new("ornn-api"));
    sandbox.credential.delivered = false;
    assert_eq!(
        scoped_bearer(Some(&reader), &sandbox).await.unwrap_err(),
        invalid_scope
    );
    assert!(reader.reads.lock().unwrap().is_empty());

    sandbox.credential.delivered = true;
    sandbox.credential.key_generation = 2;
    sandbox.credential.pending = Some(layer2_core::sandbox::SandboxCredentialAuthority {
        generation: 2,
        provider_key_id: "pending-key".into(),
        ..authority
    });
    let accepted = scoped_bearer(Some(&reader), &sandbox)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(accepted.expose(), " fixture credential ");
    assert_eq!(*reader.reads.lock().unwrap(), [(sandbox.id.clone(), 1)]);

    let mut foreign = material.clone();
    foreign.owner.0.push_str("-other");
    let mut newer = material.clone();
    newer.authority.issued_at = "2026-09-05T01:00:00Z".into();
    let mut blank = material;
    blank.value = SecretValue::new("\u{2003}\t".into());
    let changed =
        Invalid("skill reference 0: sandbox credential material changed admitted authority".into());
    for (reply, expected) in [
        (Ok(Some(foreign)), changed.clone()),
        (Ok(Some(newer)), changed.clone()),
        (Ok(Some(blank)), changed),
        (
            Ok(None),
            Unavailable("sandbox credential material is unavailable".into()),
        ),
        (
            Err(CredentialError::Unavailable("fixture details".into())),
            Unavailable("sandbox credential custody is unavailable".into()),
        ),
        (
            Err(CredentialError::Security("fixture details".into())),
            Invalid("skill reference 0: sandbox credential custody was refused".into()),
        ),
    ] {
        let reader = RecordingReader {
            reads: Mutex::new(Vec::new()),
            reply,
        };
        assert_eq!(
            scoped_bearer(Some(&reader), &sandbox).await.unwrap_err(),
            expected
        );
        assert_eq!(*reader.reads.lock().unwrap(), [(sandbox.id.clone(), 1)]);
    }
}
