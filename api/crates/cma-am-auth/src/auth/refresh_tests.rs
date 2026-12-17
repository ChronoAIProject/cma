use bson::{doc, Document};
use layer2_core::{Authorization, SubjectId};

use super::*;
use crate::auth::cookie_authorization::{require_matching_custody, CustodyError};

fn read_bson_authority(mut state: SubjectAuthState) -> SubjectAuthState {
    let tokens = state.tokens.as_mut().unwrap();
    let document = doc! { "token_expires_at": DateTime::from_system_time(tokens.expires_at) };
    let bytes = document.to_vec().unwrap();
    let stored = Document::from_reader(bytes.as_slice()).unwrap();
    tokens.expires_at = stored
        .get_datetime("token_expires_at")
        .unwrap()
        .to_system_time();
    state
}

#[test]
fn refreshed_expiry_matches_exact_browser_custody_after_bson_round_trip() {
    let millisecond = DateTime::from_system_time(SystemTime::now()).to_system_time();
    let now = millisecond + Duration::from_nanos(456_789);
    let lifetime = Duration::from_secs(3600);
    let returned = SubjectAuthState::new(
        SubjectId::new("fixture-owner"),
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: None,
            expires_at: refreshed_expiry(now, Some(lifetime.as_secs())).unwrap(),
        }),
    );
    let stored = read_bson_authority(returned.clone());
    let exact = |candidate: &SubjectAuthState| {
        require_matching_custody(
            &returned,
            returned.tokens.as_ref().unwrap(),
            candidate,
            true,
        )
    };
    assert!(exact(&stored).is_ok());
    assert_eq!(
        stored.tokens.as_ref().unwrap().expires_at,
        millisecond + lifetime
    );

    let mut changed_expiry = stored.clone();
    changed_expiry.tokens.as_mut().unwrap().expires_at += Duration::from_millis(1);
    assert!(matches!(
        exact(&read_bson_authority(changed_expiry)),
        Err(CustodyError::Changed)
    ));

    let mut replaced_token = stored.clone();
    replaced_token.tokens.as_mut().unwrap().access_token = SecretValue::new("fixture-other".into());
    assert!(matches!(exact(&replaced_token), Err(CustodyError::Changed)));

    let mut next_generation = stored.clone();
    next_generation.revision += 1;
    next_generation.token_generation += 1;
    assert!(matches!(
        exact(&next_generation),
        Err(CustodyError::Changed)
    ));

    let mut expired = stored;
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    let expired_readback = read_bson_authority(expired.clone());
    assert!(matches!(
        require_matching_custody(
            &expired,
            expired.tokens.as_ref().unwrap(),
            &expired_readback,
            true
        ),
        Err(CustodyError::Changed)
    ));
}
