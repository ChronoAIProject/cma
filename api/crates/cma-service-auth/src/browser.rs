//! Server-held, encrypted sessions. Cookies contain only random opaque handles.
use crate::browser_policy::{
    accepts_browser_payload, accepts_callback_code, accepts_callback_token, allows_login_site,
    browser_entropy, browser_handle_bytes, browser_header_plan, browser_location, browser_record_access,
    browser_revocation, browser_route_table, browser_schema_policy, browser_status, browser_validator,
    browser_store_plan, browser_ttl, bypasses_browser_session, check_origin, cookie_suffix,
    matches_callback_state, select_cookie, BrowserHeaderPlan, BrowserRecordKind, BrowserRoute,
    BrowserWrite,
};
use crate::{nyx::read_response, AuthError, NyxIdAuth};
use axum::{
    extract::{Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, DateTime, Document},
    options::{Acknowledgment, CollectionOptions, IndexOptions, ReadConcern, WriteConcern},
    Collection, Database, IndexModel,
};
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct BrowserAuth {
    auth: NyxIdAuth,
    rows: Collection<Document>,
    key: Arc<aead::LessSafeKey>,
    origin: String,
    prefix: String,
    landing: String,
    cookie: String,
}
#[derive(Serialize, Deserialize)]
struct Transaction {
    verifier: String,
}
#[derive(Serialize, Deserialize)]
struct Session {
    token: String,
}
#[derive(Deserialize)]
struct Callback {
    code: String,
    state: String,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
    token_type: String,
}

impl BrowserAuth {
    // formal: core — Parse the URL and apply browser_location before opening the existing encrypted session store. | HTTP boundary | URL parsing, driver collection construction, and AEAD key initialization are external. | browser_policy::browser_location
    pub fn new(
        auth: NyxIdAuth,
        db: &Database,
        collection: &str,
        origin: &str,
        prefix: &str,
        landing: &str,
        encryption_key: &[u8],
    ) -> Result<Self, AuthError> {
        let url = url::Url::parse(origin).map_err(|_| AuthError::Configuration)?;
        if !browser_location(
            url.scheme(),
            origin,
            &url.origin().ascii_serialization(),
            collection,
            prefix,
            landing,
        ) {
            return Err(AuthError::Configuration);
        }
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, encryption_key)
            .map_err(|_| AuthError::Configuration)?;
        let options = CollectionOptions::builder()
            .read_concern(ReadConcern::majority())
            .write_concern(WriteConcern::builder().w(Acknowledgment::Majority).build())
            .build();
        Ok(Self {
            cookie: format!("__Host-{}", auth.service.slug()),
            auth,
            rows: db.collection_with_options(collection, options),
            key: Arc::new(aead::LessSafeKey::new(key)),
            origin: origin.into(),
            prefix: prefix.into(),
            landing: landing.into(),
        })
    }
    // formal: core — Register the exact browser endpoint table. | HTTP boundary | Axum binds each typed handler and the original state. | browser_policy::browser_route_table
    pub fn routes(self: &Arc<Self>) -> Router {
        let mut router = Router::new();
        for (path, route) in browser_route_table() {
            let handler = match route {
                BrowserRoute::GetLogin => get(login),
                BrowserRoute::GetCallback => get(callback),
                BrowserRoute::GetSession => get(session),
                BrowserRoute::PostLogout => post(logout),
            };
            router = router.route(path, handler);
        }
        router.with_state(self.clone())
    }
    // formal: no decision — Attach the same credentials middleware and state to the supplied router.
    pub fn protect(self: &Arc<Self>, router: Router) -> Router {
        router.layer(middleware::from_fn_with_state(self.clone(), credentials))
    }
    // formal: core — Format the original handle and expiry with the cookie_suffix policy. | HTTP boundary | HTTP cookie serialization via Rust formatting. | browser_policy::cookie_suffix
    fn cookie_header(&self, id: &str, transaction: bool, seconds: u64) -> String {
        format!(
            "{}{}={id}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={seconds}",
            self.cookie,
            cookie_suffix(transaction)
        )
    }
    // formal: core — Read all Cookie fields for the name selected by cookie_suffix and pass the matching values to select_cookie. | HTTP boundary | HeaderMap, HeaderValue and wire cookie parsing. | browser_policy::select_cookie
    fn cookie_value(
        &self,
        headers: &HeaderMap,
        transaction: bool,
    ) -> Result<Option<String>, AuthError> {
        let name = format!("{}{}", self.cookie, cookie_suffix(transaction));
        let values: Vec<_> = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|s| s.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter_map(|(key, value)| (key == name).then_some(value))
            .collect();
        select_cookie(&values).map(|value| value.map(str::to_owned))
    }
    // formal: core — Pass the exact Origin field count, decodable first value and configured origin to check_origin. | HTTP boundary | HeaderMap and HeaderValue iteration and decoding. | browser_policy::check_origin
    fn csrf(&self, headers: &HeaderMap) -> Result<(), AuthError> {
        check_origin(
            headers.get_all(header::ORIGIN).iter().count(),
            headers
                .get(header::ORIGIN)
                .and_then(|value| value.to_str().ok()),
            &self.origin,
        )
    }
    // formal: core — Store the planned browser record kind and lifetime with the issued handle. | MongoDB boundary | Clock, encrypted serialization and the original insert supply their own results. | browser_policy::browser_store_plan
    async fn save(
        &self,
        write: BrowserWrite,
        value: &impl Serialize,
    ) -> Result<String, AuthError> {
        let (kind, seconds) = browser_store_plan(write);
        let (kind, _) = browser_record_access(kind);
        let id = random()?;
        let hash = hash(&id);
        let mut bytes = serde_json::to_vec(value).map_err(|_| AuthError::Unavailable)?;
        let mut nonce = [0u8; 12];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| AuthError::Unavailable)?;
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(format!("{}:{kind}:{hash}", self.cookie).as_bytes()),
                &mut bytes,
            )
            .map_err(|_| AuthError::Unavailable)?;
        let payload = [nonce.to_vec(), bytes].concat();
        self.rows.insert_one(doc!{"_id":hash,"kind":kind,"payload":Binary{subtype:BinarySubtype::Generic,bytes:payload},"expires_at":DateTime::from_system_time(SystemTime::now()+Duration::from_secs(seconds))}).await.map_err(|_|AuthError::Unavailable)?;
        Ok(id)
    }
    // formal: core — Consume a login transaction once or read a session, then check the stored payload length. | MongoDB boundary | MongoDB supplies the row and the authenticated decoder supplies the bytes or its error. | browser_policy::browser_record_access
    async fn load<T: serde::de::DeserializeOwned>(
        &self,
        id: &str,
        kind: BrowserRecordKind,
    ) -> Result<T, AuthError> {
        let (kind, consume) = browser_record_access(kind);
        let hash = hash(id);
        let filter = doc! {"_id":&hash,"kind":kind,"expires_at":{"$gt":DateTime::now()}};
        let row = if consume {
            self.rows.find_one_and_delete(filter).await
        } else {
            self.rows.find_one(filter).await
        }
        .map_err(|_| AuthError::Unavailable)?
        .ok_or(AuthError::Unauthenticated)?;
        let payload = row
            .get_binary_generic("payload")
            .map_err(|_| AuthError::Unavailable)?;
        if !accepts_browser_payload(payload.len()) {
            return Err(AuthError::Unavailable);
        }
        let nonce: [u8; 12] = payload[..12]
            .try_into()
            .map_err(|_| AuthError::Unavailable)?;
        let mut bytes = payload[12..].to_vec();
        let plain = self
            .key
            .open_in_place(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(format!("{}:{kind}:{hash}", self.cookie).as_bytes()),
                &mut bytes,
            )
            .map_err(|_| AuthError::Unauthenticated)?;
        serde_json::from_slice(plain).map_err(|_| AuthError::Unavailable)
    }
    // formal: core — Forward an explicit Authorization header or follow the proved cookie plan. | HTTP boundary | Axum supplies the original header and method. check_origin checks the observed Origin before the cookie read when required. | browser_policy::browser_header_plan
    async fn headers(&self, headers: &HeaderMap, method: &Method) -> Result<HeaderMap, AuthError> {
        let plan = browser_header_plan(
            headers.get(header::AUTHORIZATION).map(HeaderValue::as_bytes),
            method.as_str(),
        );
        if plan == BrowserHeaderPlan::ForwardAuthorization {
            return Ok(headers.clone());
        }
        let Some(id) = self.cookie_value(headers, false)? else {
            return Ok(headers.clone());
        };
        if plan == BrowserHeaderPlan::CheckOriginThenReadCookie {
            self.csrf(headers)?;
        }
        let value: Session = self.load(&id, BrowserRecordKind::Session).await?;
        let mut next = headers.clone();
        next.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", value.token))
                .map_err(|_| AuthError::Unauthenticated)?,
        );
        Ok(next)
    }
}
// formal: core — Apply the exact path exemption before reading browser credentials. | HTTP boundary | Axum supplies the path and Next future. The middleware forwards the result of the header plan. | browser_policy::bypasses_browser_session
async fn credentials(
    State(auth): State<Arc<BrowserAuth>>,
    mut request: Request,
    next: Next,
) -> Response {
    // OAuth and health routes are independent of an expired browser session.
    if bypasses_browser_session(request.uri().path().as_bytes()) {
        return next.run(request).await;
    }
    match auth.headers(request.headers(), request.method()).await {
        Ok(headers) => {
            *request.headers_mut() = headers;
            next.run(request).await
        }
        Err(e) => e.into_response(),
    }
}
// formal: core — Apply the proved fetch-site gate before minting or storing a login transaction. | HTTP boundary | Axum supplies the fetch-site header and serializes the redirect. The driver stores the admitted login transaction. | browser_policy::allows_login_site
async fn login(
    State(auth): State<Arc<BrowserAuth>>,
    headers: HeaderMap,
) -> Result<Response, AuthError> {
    if !allows_login_site(headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())) {
        return Err(AuthError::Forbidden);
    }
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
    let id = auth
        .save(BrowserWrite::Transaction, &Transaction { verifier })
        .await?;
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", auth.auth.issuer()))
        .map_err(|_| AuthError::Configuration)?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", &auth.auth.client_id),
        (
            "redirect_uri",
            &format!("{}{}{}", auth.origin, auth.prefix, "/auth/callback"),
        ),
        ("scope", "openid profile roles"),
        ("resource", &auth.auth.public_identity.resource),
        ("state", &id),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    Ok((
        [
            (header::SET_COOKIE, auth.cookie_header(&id, true, 300)),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Redirect::to(url.as_str()),
    )
        .into_response())
}
// formal: core — Validate the code and match state before consuming the transaction, then apply the proved token and expiry checks before rotating the local session. | HTTP boundary | Headers, MongoDB, Reqwest and the clock supply observations. The cookie selector supplies the previous handle for revocation before insertion. | browser_policy::matches_callback_state
async fn callback(
    State(auth): State<Arc<BrowserAuth>>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Result<Response, AuthError> {
    if !accepts_callback_code(query.code.len())
        || !matches_callback_state(
            auth.cookie_value(&headers, true)?.as_deref(),
            &query.state,
        )
    {
        return Err(AuthError::Unauthenticated);
    }
    let tx: Transaction = auth
        .load(&query.state, BrowserRecordKind::Transaction)
        .await?;
    let response = auth
        .auth
        .http
        .post(format!("{}/oauth/token", auth.auth.issuer()))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", &query.code),
            ("client_id", &auth.auth.client_id),
            ("client_secret", auth.auth.client_secret.as_ref()),
            (
                "redirect_uri",
                &format!("{}{}{}", auth.origin, auth.prefix, "/auth/callback"),
            ),
            ("code_verifier", &tx.verifier),
            ("resource", &auth.auth.public_identity.resource),
        ])
        .send()
        .await
        .map_err(|_| AuthError::Unavailable)?;
    let token: Token = read_response(response).await?;
    if !accepts_callback_token(token.token_type.as_bytes(), token.access_token.len()) {
        return Err(AuthError::Unauthenticated);
    }
    let mut authorization = HeaderMap::new();
    authorization.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", token.access_token))
            .map_err(|_| AuthError::Unauthenticated)?,
    );
    let principal = auth.auth.authenticate(&authorization).await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AuthError::Unavailable)?
        .as_secs();
    let ttl = browser_ttl(principal.expires_at, now);
    if ttl == 0 {
        return Err(AuthError::Unauthenticated);
    }
    // Rotate and revoke the previous local session, even for an account switch.
    let previous = auth.cookie_value(&headers, false)?;
    if let Some((old, kind)) = browser_revocation(previous.as_deref()) {
        auth.rows
            .delete_one(doc! {"_id":hash(old),"kind":kind})
            .await
            .map_err(|_| AuthError::Unavailable)?;
    }
    let id = auth
        .save(
            BrowserWrite::Session(ttl),
            &Session {
                token: token.access_token,
            },
        )
        .await?;
    let mut response = Redirect::to(&auth.landing).into_response();
    for value in [
        auth.cookie_header(&id, false, ttl),
        auth.cookie_header("", true, 0),
    ] {
        response.headers_mut().append(
            header::SET_COOKIE,
            HeaderValue::from_str(&value).map_err(|_| AuthError::Unavailable)?,
        );
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(response)
}
// formal: core — Obtain browser credentials, authenticate them, and return the exact admitted principal projection. | HTTP boundary | Headers and the issuer supply the credentials and principal. | session::view::session_view
async fn session(
    State(auth): State<Arc<BrowserAuth>>,
    headers: HeaderMap,
) -> Result<Response, AuthError> {
    let headers = auth.headers(&headers, &Method::GET).await?;
    let principal = auth.auth.authenticate(&headers).await?;
    Ok(crate::session::session_response(&principal))
}
// formal: core — Check Origin before selecting the cookie and delete exactly its session row before clearing the cookie. | MongoDB boundary | Preserve the original write acknowledgement or driver error. | browser_policy::browser_revocation
async fn logout(
    State(auth): State<Arc<BrowserAuth>>,
    headers: HeaderMap,
) -> Result<Response, AuthError> {
    auth.csrf(&headers)?;
    let selected = auth.cookie_value(&headers, false)?;
    if let Some((id, kind)) = browser_revocation(selected.as_deref()) {
        auth.rows
            .delete_one(doc! {"_id":hash(id),"kind":kind})
            .await
            .map_err(|_| AuthError::Unavailable)?;
    }
    Ok((
        [
            (header::SET_COOKIE, auth.cookie_header("", false, 0)),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        StatusCode::NO_CONTENT,
    )
        .into_response())
}
// formal: core — Encode only the complete successful entropy buffer. | system entropy and base64 | Ring supplies the fill result and the encoder supplies the wire representation. | browser_policy::browser_entropy
fn random() -> Result<String, AuthError> {
    let mut bytes = [0u8; 32];
    let observed = SystemRandom::new()
        .fill(&mut bytes)
        .map(|()| bytes)
        .map_err(|_| ());
    Ok(URL_SAFE_NO_PAD.encode(browser_entropy(observed)?))
}
// formal: core — Encode the SHA-256 digest of the complete original handle. | Ring and base64 | Ring digests the proved byte slice once and base64url encodes that result without padding. | browser_policy::browser_handle_bytes
fn hash(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, browser_handle_bytes(value)))
}
impl IntoResponse for AuthError {
    // formal: core — Use browser_status for the HTTP status and preserve the existing error detail and no-store header. | HTTP boundary | Axum response and Serde JSON construction. | browser_policy::browser_status
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(browser_status(&self)).expect("valid browser status");
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"status":status.as_u16(),"detail":self.to_string()})),
        )
            .into_response()
    }
}

// formal: core — Encode all fields and exact order from browser_validator. | BSON boundary | The document macro writes only the schema and fields selected by the proved rule. | browser_policy::browser_validator
pub fn validator() -> Document {
    let plan = browser_validator();
    let (additional_key, additional) = plan.additional_fields;
    let (required_key, required) = plan.required;
    let (id_key, id_kind) = plan.id;
    let (kind_key, kind_op, allowed) = plan.kind;
    let (payload_key, payload_kind) = plan.payload;
    let (expires_key, expires_kind) = plan.expires;
    doc! {
        (plan.schema): {
            (plan.bson_type): plan.object,
            additional_key: additional,
            required_key: required.to_vec(),
            (plan.properties): {
                id_key: {(plan.bson_type): id_kind},
                kind_key: {kind_op: allowed.to_vec()},
                payload_key: {(plan.bson_type): payload_kind},
                expires_key: {(plan.bson_type): expires_kind},
            },
        },
    }
}
// formal: core — Apply the exact browser collection creation and expiry policy. | MongoDB boundary | The migration driver supplies each acknowledgement and index creation waits for collection success. | browser_policy::browser_schema_policy
pub async fn migrate(db: &Database, collection: &str) -> Result<(), mongodb::error::Error> {
    let policy = browser_schema_policy();
    cma_service_migrations::collection(db, collection, validator(), policy.create).await?;
    let keys = Document::from_iter([(
        policy.expiration_field.to_owned(),
        mongodb::bson::Bson::Int32(policy.expiration_order),
    )]);
    cma_service_migrations::indexes(
        db,
        collection,
        vec![IndexModel::builder()
            .keys(keys)
            .options(
                IndexOptions::builder()
                    .expire_after(Duration::from_secs(policy.expiration_seconds))
                    .build(),
            )
            .build()],
    )
    .await?;
    Ok(())
}
