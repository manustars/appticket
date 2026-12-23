//! Signing in through an OpenID Connect identity provider of the installation: authorization code
//! with PKCE, state and nonce checked, the ID token validated against the provider's keys
//! (docs/domain-rules.md, "Signing in"; ADR 0008); and signing out there too, by RP-Initiated
//! Logout (ADR 0013). The same code serves each of the core's providers, told apart by their
//! [`Side`].

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use openidconnect::core::{
    CoreAuthDisplay, CoreAuthPrompt, CoreErrorResponseType, CoreGenderClaim, CoreJsonWebKey,
    CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm, CoreResponseType,
    CoreRevocableToken, CoreRevocationErrorResponse, CoreTokenIntrospectionResponse, CoreTokenType,
};
use openidconnect::{
    AdditionalClaims, AuthenticationFlow, AuthorizationCode, ClientId, ClientSecret, CsrfToken,
    EmptyExtraTokenFields, EndpointMaybeSet, EndpointNotSet, EndpointSet, IdTokenFields, IssuerUrl,
    Nonce, PkceCodeChallenge, PkceCodeVerifier, ProviderMetadataWithLogout, RedirectUrl, Scope,
    StandardErrorResponse, StandardTokenResponse, TokenResponse,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::IntoParams;

use crate::auth;
use crate::identities::{AuthorizedGroup, Identity};
use crate::sign_in_limits::AddressKey;

mod check;

/// The development Keycloak (`dev/keycloak`, started by compose.yaml and in CI), for tests.
#[cfg(test)]
pub mod keycloak {
    /// The realm's issuer.
    pub const ISSUER: &str = "http://127.0.0.1:55080/realms/helpdesk";
    /// The secret of the client `hd-core`.
    pub const SECRET: &str = "dev-only-client-secret";
    /// The issuer of the realm for requesters.
    pub const REQUESTERS_ISSUER: &str = "http://127.0.0.1:55080/realms/requesters";
    /// The secret of its client `hd-portal`.
    pub const PORTAL_SECRET: &str = "dev-only-portal-client-secret";

    /// The settings of an identity provider at `issuer`, with the client `client_id` and its
    /// `secret`.
    pub fn settings(issuer: &str, client_id: &str, secret: &str) -> super::Settings {
        super::Settings {
            issuer: Some(issuer.to_owned()),
            client_id: Some(client_id.to_owned()),
            client_secret: crate::secret::OidcClientSecret::given(secret),
            label: None,
            authorized_group: None,
            group_claim: "groups".to_owned(),
        }
    }
}

/// A side beside the agents', with invented variables and places, as the identity provider for
/// requesters (ADR 0017) is one; for tests that each step follows the side it is given.
#[cfg(test)]
pub mod other_side {
    /// The side.
    pub const SIDE: super::Side = super::Side {
        name: "other",
        variable_prefix: "HD_OTHER_OIDC",
        begin_path: "/api/other/identity-provider",
        callback_path: "/api/other/identity-provider/callback",
        state_cookie: "hd_other_sign_in_state",
        sign_in_page: "/other/",
    };

    /// The settings of a provider of the side at `issuer`, with an invented client.
    pub fn given(issuer: &str) -> super::Given {
        super::Given {
            issuer: Some(issuer.to_owned()),
            client_id: Some("brightfield-portal".to_owned()),
            client_secret: Some("invented-secret".to_owned()),
            label: None,
            authorized_group: None,
            group_claim: "groups".to_owned(),
        }
    }

    /// The side's provider at `issuer`, for a core at http://127.0.0.1:8080.
    pub fn config(issuer: &str) -> super::Config {
        super::Config::new(SIDE, given(issuer), Some("http://127.0.0.1:8080"))
            .unwrap()
            .unwrap()
    }
}

/// Where the agents' provider sends the browser back to, under the core's public URL.
pub const CALLBACK_PATH: &str = "/api/session/identity-provider/callback";

/// What sets one of the core's identity providers apart from another: the variables its settings
/// come from, which what the core says of them names, and its places in the help desk. The
/// identity provider for requesters (ADR 0017) is a second side beside the agents'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Side {
    /// Its name, which the sign-ins under way and the log tell the sides apart by.
    pub name: &'static str,
    /// The prefix of the variables, such as HD_OIDC for HD_OIDC_ISSUER and the others.
    pub variable_prefix: &'static str,
    /// Where the browser sets out from. The cookie that keeps a sign-in's state is sent under it
    /// only, so the callback is under it too, which a test checks of every side.
    pub begin_path: &'static str,
    /// Where the provider sends the browser back to, under the core's public URL.
    pub callback_path: &'static str,
    /// The cookie that keeps a sign-in's state in the browser that set out, until it comes back.
    pub state_cookie: &'static str,
    /// The sign-in page: it says why a sign-in did not open a session, and the provider sends the
    /// browser back to it once it has ended its session.
    pub sign_in_page: &'static str,
}

impl Side {
    /// The variable `name` of this side, such as HD_OIDC_ISSUER for ISSUER.
    pub fn variable(&self, name: &str) -> String {
        format!("{}_{name}", self.variable_prefix)
    }
}

/// The agents' identity provider (ADR 0008).
pub const AGENTS: Side = Side {
    name: "agents",
    variable_prefix: "HD_OIDC",
    begin_path: "/api/session/identity-provider",
    callback_path: CALLBACK_PATH,
    state_cookie: "hd_sign_in_state",
    sign_in_page: "/",
};

/// The identity provider for requesters, who sign in to the portal through it (ADR 0017). Its
/// places are under the portal's API, where the portal's session cookie is sent.
pub const REQUESTERS: Side = Side {
    name: "requesters",
    variable_prefix: "HD_PORTAL_OIDC",
    begin_path: "/api/portal/identity-provider",
    callback_path: "/api/portal/identity-provider/callback",
    state_cookie: "hd_portal_sign_in_state",
    sign_in_page: "/portal/",
};

/// The agents' identity provider's settings, from the deployment. Without an issuer, a client id
/// and a client secret there is no identity provider and nothing changes.
#[derive(clap::Args, Debug, Clone)]
pub struct Settings {
    /// The OpenID Connect issuer, such as https://login.example.com/realms/staff: the provider's
    /// configuration is read from <issuer>/.well-known/openid-configuration. https:// unless the
    /// provider is on this machine.
    #[arg(long = "oidc-issuer", env = "HD_OIDC_ISSUER")]
    pub issuer: Option<String>,
    /// The client id the provider knows the help desk by.
    #[arg(long = "oidc-client-id", env = "HD_OIDC_CLIENT_ID")]
    pub client_id: Option<String>,
    #[command(flatten)]
    pub client_secret: crate::secret::OidcClientSecret,
    /// What the sign-in button names: "Sign in with <label>".
    #[arg(long = "oidc-label", env = "HD_OIDC_LABEL")]
    pub label: Option<String>,
    /// The authorized group: only those the provider says are in it sign in, checked at every
    /// sign-in, and someone in it who is not an agent yet becomes one. Unset, only existing
    /// agents sign in.
    #[arg(long = "oidc-authorized-group", env = "HD_OIDC_AUTHORIZED_GROUP")]
    pub authorized_group: Option<String>,
    /// The ID token claim that lists the person's groups (or roles) the authorized group is
    /// looked for in.
    #[arg(
        long = "oidc-group-claim",
        env = "HD_OIDC_GROUP_CLAIM",
        default_value = "groups"
    )]
    pub group_claim: String,
}

/// The identity provider for requesters' settings, from the deployment, named as the agents' are
/// with HD_PORTAL_ before them. Without an issuer, a client id and a client secret there is no
/// identity provider for requesters, and requesters sign in with e-mail links only.
#[derive(clap::Args, Debug, Clone)]
pub struct PortalSettings {
    /// The OpenID Connect issuer of the identity provider for requesters, such as
    /// https://login.example.com/realms/customers. https:// unless the provider is on this machine.
    // Named apart from the agents' settings, which share the command and these fields' names.
    #[arg(
        id = "portal_oidc_issuer",
        long = "portal-oidc-issuer",
        env = "HD_PORTAL_OIDC_ISSUER",
        value_name = "ISSUER"
    )]
    pub issuer: Option<String>,
    /// The client id the identity provider for requesters knows the portal by.
    #[arg(
        id = "portal_oidc_client_id",
        long = "portal-oidc-client-id",
        env = "HD_PORTAL_OIDC_CLIENT_ID",
        value_name = "CLIENT_ID"
    )]
    pub client_id: Option<String>,
    #[command(flatten)]
    pub client_secret: crate::secret::PortalOidcClientSecret,
    /// What the portal's sign-in button names: "Sign in with <label>".
    #[arg(
        id = "portal_oidc_label",
        long = "portal-oidc-label",
        env = "HD_PORTAL_OIDC_LABEL",
        value_name = "LABEL"
    )]
    pub label: Option<String>,
    /// The authorized group for requesters: only those the provider says are in it sign in to
    /// the portal, checked at every sign-in; being in it makes nobody a requester the portal's
    /// rules would not make. Unset, everyone the provider signs in goes by those rules.
    #[arg(
        id = "portal_oidc_authorized_group",
        long = "portal-oidc-authorized-group",
        env = "HD_PORTAL_OIDC_AUTHORIZED_GROUP",
        value_name = "AUTHORIZED_GROUP"
    )]
    pub authorized_group: Option<String>,
    /// The ID token claim that lists the person's groups (or roles) the authorized group for
    /// requesters is looked for in.
    #[arg(
        id = "portal_oidc_group_claim",
        long = "portal-oidc-group-claim",
        env = "HD_PORTAL_OIDC_GROUP_CLAIM",
        value_name = "GROUP_CLAIM",
        default_value = "groups"
    )]
    pub group_claim: String,
}

/// Where the authorized group is looked for: a claim of the ID token, and the value it must hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedGroupClaim {
    pub claim: String,
    pub value: String,
}

impl AuthorizedGroupClaim {
    /// Whether the ID token's claims put the person in the authorized group: the claim is the
    /// value, or a list that holds it, compared exactly. Anything else is not.
    fn check(&self, claims: &OtherClaims) -> AuthorizedGroup {
        let member = match claims.0.get(&self.claim) {
            Some(serde_json::Value::String(value)) => *value == self.value,
            Some(serde_json::Value::Array(values)) => values
                .iter()
                .any(|value| value.as_str() == Some(self.value.as_str())),
            _ => false,
        };
        if member {
            AuthorizedGroup::Member
        } else {
            AuthorizedGroup::NotMember
        }
    }

    /// What the claim holds, for the log of a refusal: telling a claim the provider does not send
    /// from a group named otherwise there, such as by its path.
    fn held(&self, claims: &OtherClaims) -> String {
        claims.0.get(&self.claim).map_or_else(
            || "nothing: the ID token has no such claim".to_owned(),
            serde_json::Value::to_string,
        )
    }
}

/// An identity provider's settings as given, whichever side's variables they came from, with the
/// client secret already read. Not Debug, which would show the secret.
pub struct Given {
    pub issuer: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub label: Option<String>,
    pub authorized_group: Option<String>,
    pub group_claim: String,
}

/// A configured identity provider.
#[derive(Debug, Clone)]
pub struct Config {
    /// Which of the core's identity providers this is.
    pub side: Side,
    pub issuer: IssuerUrl,
    pub client_id: ClientId,
    pub client_secret: ClientSecret,
    /// The callback under the core's public URL.
    pub redirect: RedirectUrl,
    /// The side's sign-in page, at the core's public URL, which the provider sends the browser
    /// back to once it has ended its session.
    pub sign_in_page: url::Url,
    pub label: String,
    /// The authorized group, when the installation names one.
    pub authorized_group: Option<AuthorizedGroupClaim>,
}

impl Config {
    /// The agents' provider the settings configure, if any. `public_url` is the core's
    /// (HD_PUBLIC_URL), which the provider sends agents back to.
    pub fn from_settings(
        settings: Settings,
        public_url: Option<&str>,
    ) -> anyhow::Result<Option<Config>> {
        let given = Given {
            issuer: settings.issuer,
            client_id: settings.client_id,
            client_secret: settings.client_secret.read()?,
            label: settings.label,
            authorized_group: settings.authorized_group,
            group_claim: settings.group_claim,
        };
        Config::new(AGENTS, given, public_url)
    }

    /// The identity provider for requesters the settings configure, if any. `public_url` is the
    /// core's (HD_PUBLIC_URL), which the provider sends requesters back to.
    pub fn from_portal_settings(
        settings: PortalSettings,
        public_url: Option<&str>,
    ) -> anyhow::Result<Option<Config>> {
        let given = Given {
            issuer: settings.issuer,
            client_id: settings.client_id,
            client_secret: settings.client_secret.read()?,
            label: settings.label,
            authorized_group: settings.authorized_group,
            group_claim: settings.group_claim,
        };
        Config::new(REQUESTERS, given, public_url)
    }

    /// The provider of `side` the settings configure, if any: what is missing or wrong is said
    /// with the side's variables. `public_url` is the core's (HD_PUBLIC_URL), which the provider
    /// sends the browser back to.
    pub fn new(
        side: Side,
        given: Given,
        public_url: Option<&str>,
    ) -> anyhow::Result<Option<Config>> {
        let trimmed =
            |value: Option<String>| value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let issuer = trimmed(given.issuer);
        let client_id = trimmed(given.client_id);
        let secret = given.client_secret;
        let authorized_group = trimmed(given.authorized_group);
        if issuer.is_none() && client_id.is_none() && secret.is_none() && authorized_group.is_none()
        {
            return Ok(None);
        }
        let issuer_variable = side.variable("ISSUER");
        let mut missing = Vec::new();
        if issuer.is_none() {
            missing.push(issuer_variable.clone());
        }
        if client_id.is_none() {
            missing.push(side.variable("CLIENT_ID"));
        }
        if secret.is_none() {
            let secret = side.variable("CLIENT_SECRET");
            missing.push(format!("{secret} (or {secret}_FILE)"));
        }
        let public_url = trimmed(public_url.map(str::to_owned));
        if public_url.is_none() {
            missing.push("HD_PUBLIC_URL".to_owned());
        }
        if !missing.is_empty() {
            bail!(
                "the OpenID Connect identity provider is configured in part: set {} too",
                missing.join(", ")
            );
        }
        let client_secret = secret.unwrap_or_default();
        let issuer = issuer.unwrap_or_default();
        secure_unless_local(&issuer, &issuer_variable)?;
        let public_url = public_url.unwrap_or_default();
        secure_unless_local(&public_url, "HD_PUBLIC_URL")?;
        let authorized_group = match authorized_group {
            None => None,
            Some(value) => {
                let claim = given.group_claim.trim();
                if claim.is_empty() {
                    bail!(
                        "{} is empty: name the claim the authorized group is in",
                        side.variable("GROUP_CLAIM")
                    );
                }
                Some(AuthorizedGroupClaim {
                    claim: claim.to_owned(),
                    value,
                })
            }
        };
        let public_url = public_url.trim_end_matches('/');
        let redirect = format!("{public_url}{}", side.callback_path);
        Ok(Some(Config {
            side,
            sign_in_page: url::Url::parse(&format!("{public_url}{}", side.sign_in_page))
                .context("HD_PUBLIC_URL is not a URL")?,
            issuer: IssuerUrl::new(issuer)
                .with_context(|| format!("{issuer_variable} is not a URL"))?,
            client_id: ClientId::new(client_id.unwrap_or_default()),
            client_secret: ClientSecret::new(client_secret),
            redirect: RedirectUrl::new(redirect).context("HD_PUBLIC_URL is not a URL")?,
            label: trimmed(given.label).unwrap_or_else(|| "OpenID Connect".to_owned()),
            authorized_group,
        }))
    }
}

/// The configured identity provider, as the core talks to it.
#[derive(Debug)]
pub struct Provider {
    config: Config,
    http: reqwest::Client,
}

impl Provider {
    pub fn new(config: Config) -> anyhow::Result<Arc<Provider>> {
        // The provider's answers are used as they come: following a redirect could lead the
        // core's requests elsewhere.
        let http = crate::http_client::http_client(reqwest::redirect::Policy::none())?;
        Ok(Arc::new(Provider { config, http }))
    }

    /// Which of the core's identity providers this is.
    pub fn side(&self) -> Side {
        self.config.side
    }

    /// What the sign-in button names.
    pub fn label(&self) -> &str {
        &self.config.label
    }

    /// The issuer, which the identities of the provider's people are linked under.
    pub fn issuer(&self) -> &str {
        self.config.issuer.as_str()
    }

    /// The provider's endpoints and keys, read from its discovery document every time: a sign-in
    /// or a sign-out is rare enough, and a key the provider rotated is seen at once.
    async fn metadata(&self) -> anyhow::Result<ProviderMetadataWithLogout> {
        let http = |request| send(self.http.clone(), request);
        ProviderMetadataWithLogout::discover_async(self.config.issuer.clone(), &http)
            .await
            .context("reading the identity provider's configuration")
    }

    async fn client(&self) -> anyhow::Result<Client> {
        let metadata = self.metadata().await?;
        Ok(Client::from_provider_metadata(
            metadata,
            self.config.client_id.clone(),
            Some(self.config.client_secret.clone()),
        )
        .set_redirect_uri(self.config.redirect.clone()))
    }

    /// Where to send the browser for the provider to end its session too, once the help desk's
    /// has ended: its end-session endpoint, with the sign-in's ID token as a hint and the sign-in
    /// page to come back to. None when the provider offers no end-session endpoint.
    pub async fn sign_out(&self, id_token: &auth::IdToken) -> anyhow::Result<Option<url::Url>> {
        let metadata = self.metadata().await?;
        let Some(endpoint) = &metadata.additional_metadata().end_session_endpoint else {
            return Ok(None);
        };
        let mut url = endpoint.url().clone();
        url.query_pairs_mut()
            .append_pair("id_token_hint", id_token.secret())
            .append_pair("client_id", self.config.client_id.as_str())
            .append_pair(
                "post_logout_redirect_uri",
                self.config.sign_in_page.as_str(),
            );
        Ok(Some(url))
    }

    /// Sets a sign-in out from `address`: where to send the browser, and the state it must
    /// bring back; or, with too many sign-ins under way from that address on the provider's side,
    /// how long until one ends. The provider is asked only for a sign-in allowed to set out.
    ///
    /// `replaced` is the state the browser kept from the sign-in it set out with before, if any:
    /// still under way on this side, that one ends and gives its place up, wherever it set out
    /// from. A sign-in refused for the address's limit leaves it under way.
    pub async fn begin(
        &self,
        db: &PgPool,
        address: IpAddr,
        replaced: Option<&str>,
    ) -> anyhow::Result<Begin> {
        forget_ended_sign_ins(db).await;
        let side = self.config.side.name;
        let address = AddressKey::new(address).0;
        let state = CsrfToken::new_random();
        let nonce = Nonce::new_random();
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let state_hash = auth::token_hash(state.secret());
        let mut tx = db.begin().await?;
        // One address of a side at a time, so that sign-ins set out at once are all counted. Each
        // side counts its own, so that requesters never hold agents back.
        sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2 || ' ' || $3))")
            .bind(crate::advisory_locks::PROVIDER_SIGN_INS_FROM_ADDRESS)
            .bind(side)
            .bind(&address)
            .execute(&mut *tx)
            .await?;
        if let Some(replaced) = replaced {
            // Before the count, so that a browser whose address is at the limit can start again.
            // One set out from another address needs no turn there: that count only goes down.
            sqlx::query(
                "DELETE FROM identity_provider_sign_ins WHERE state_hash = $1 AND side = $2",
            )
            .bind(auth::token_hash(replaced))
            .bind(side)
            .execute(&mut *tx)
            .await?;
        }
        let (under_way, first_ends_in): (i64, Option<f64>) = sqlx::query_as(
            "SELECT count(*), extract(epoch FROM min(expires_at) - now())::float8
             FROM identity_provider_sign_ins
             WHERE side = $1 AND address = $2 AND expires_at > now()",
        )
        .bind(side)
        .bind(&address)
        .fetch_one(&mut *tx)
        .await?;
        if under_way >= UNDER_WAY_PER_ADDRESS {
            let wait = first_ends_in.unwrap_or_default().max(1.0);
            return Ok(Begin::TooMany {
                retry_after: Duration::from_secs_f64(wait),
            });
        }
        sqlx::query(
            "INSERT INTO identity_provider_sign_ins
                 (state_hash, nonce, pkce_verifier, side, address, expires_at)
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6))",
        )
        .bind(&state_hash)
        .bind(nonce.secret())
        .bind(verifier.secret())
        .bind(side)
        .bind(&address)
        .bind(SIGN_IN_TIME.as_secs_f64())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let client = match self.client().await {
            Ok(client) => client,
            Err(error) => {
                // Nothing will come back: it does not count as under way.
                let _ = sqlx::query("DELETE FROM identity_provider_sign_ins WHERE state_hash = $1")
                    .bind(&state_hash)
                    .execute(db)
                    .await;
                return Err(error);
            }
        };
        let state_kept = state.secret().clone();
        let (url, _, _) = client
            .authorize_url(
                AuthenticationFlow::<CoreResponseType>::AuthorizationCode,
                move || state,
                move || nonce,
            )
            .add_scope(Scope::new("email".to_owned()))
            .add_scope(Scope::new("profile".to_owned()))
            .set_pkce_challenge(challenge)
            .url();
        Ok(Begin::Redirect(ProviderRedirect {
            url,
            state: state_kept,
        }))
    }

    /// Checks the browser's return from the provider and the ID token it leads to: who signed
    /// in. `state_cookie` is the state the browser kept from [`Provider::begin`].
    pub async fn finish(
        &self,
        db: &PgPool,
        state_cookie: Option<&str>,
        query: &CallbackQuery,
    ) -> anyhow::Result<Identity> {
        if let Some(error) = &query.error {
            return Err(BrowserError(format!("the identity provider answered {error}")).into());
        }
        let (Some(code), Some(state)) = (&query.code, &query.state) else {
            return Err(
                BrowserError("the identity provider's answer has no code or state".into()).into(),
            );
        };
        if state_cookie != Some(state.as_str()) {
            return Err(
                BrowserError("the state is not the one this browser set out with".into()).into(),
            );
        }
        // A sign-in set out from the other side does not come back here.
        let pending: Option<(String, String)> = sqlx::query_as(
            "DELETE FROM identity_provider_sign_ins
             WHERE state_hash = $1 AND side = $2 AND expires_at > now()
             RETURNING nonce, pkce_verifier",
        )
        .bind(auth::token_hash(state))
        .bind(self.config.side.name)
        .fetch_optional(db)
        .await?;
        let Some((nonce, verifier)) = pending else {
            return Err(BrowserError("the sign-in is unknown, used or expired".into()).into());
        };
        let client = self.client().await?;
        let http = |request| send(self.http.clone(), request);
        let tokens = client
            .exchange_code(AuthorizationCode::new(code.clone()))?
            .set_pkce_verifier(PkceCodeVerifier::new(verifier))
            .request_async(&http)
            .await
            .context("exchanging the code at the identity provider")?;
        let id_token = tokens
            .id_token()
            .context("the identity provider sent no ID token")?;
        let claims = id_token
            .claims(&client.id_token_verifier(), &Nonce::new(nonce))
            .context("checking the ID token")?;
        let name = claims
            .name()
            .and_then(|name| name.get(None))
            .map(|name| name.to_string())
            .or_else(|| {
                let given = claims.given_name().and_then(|n| n.get(None));
                let family = claims.family_name().and_then(|n| n.get(None));
                let parts: Vec<String> =
                    [given.map(|n| n.to_string()), family.map(|n| n.to_string())]
                        .into_iter()
                        .flatten()
                        .collect();
                (!parts.is_empty()).then(|| parts.join(" "))
            });
        Ok(Identity {
            issuer: self.config.issuer.as_str().to_owned(),
            subject: claims.subject().as_str().to_owned(),
            email: claims.email().map(|email| email.as_str().to_owned()),
            email_verified: claims.email_verified() == Some(true),
            name,
            id_token: Some(auth::IdToken::new(id_token.to_string())),
            authorized_group: match &self.config.authorized_group {
                None => AuthorizedGroup::NotConfigured,
                Some(group) => {
                    let answer = group.check(claims.additional_claims());
                    if answer == AuthorizedGroup::NotMember {
                        tracing::info!(
                            side = self.config.side.name,
                            subject = claims.subject().as_str(),
                            claim = group.claim,
                            held = group.held(claims.additional_claims()),
                            "the ID token does not put the person in the authorized group"
                        );
                    }
                    answer
                }
            },
        })
    }
}

/// A return from the provider that the browser brought and the core does not take, before the
/// provider is asked anything: it says nothing of the provider, since anyone can bring one.
#[derive(Debug)]
pub struct BrowserError(String);

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BrowserError {}

/// How long the browser has to come back from the provider.
const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);
/// How many sign-ins may be under way from one address at once.
const UNDER_WAY_PER_ADDRESS: i64 = 20;

/// What setting a sign-in out gives.
pub enum Begin {
    Redirect(ProviderRedirect),
    /// Too many sign-ins under way from the address; the first ends after `retry_after`.
    TooMany {
        retry_after: Duration,
    },
}

/// Deletes sign-ins that ended, without waiting for a row another request holds. A failure is
/// only logged: the next sign-in tries again.
async fn forget_ended_sign_ins(db: &PgPool) {
    let deleted = sqlx::query(
        "DELETE FROM identity_provider_sign_ins WHERE state_hash IN (
             SELECT state_hash FROM identity_provider_sign_ins WHERE expires_at <= now()
             LIMIT 1000 FOR UPDATE SKIP LOCKED)",
    )
    .execute(db)
    .await;
    if let Err(error) = deleted {
        tracing::warn!(%error, "deleting ended sign-ins through the identity provider");
    }
}

/// Where to send the browser to sign in at the provider, and the state it must bring back.
pub struct ProviderRedirect {
    /// The provider's page to send the browser to.
    pub url: url::Url,
    /// The state the browser keeps until it comes back.
    pub state: String,
}

/// What the provider sends the browser back with.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    /// The provider's refusal, such as `access_denied`.
    pub error: Option<String>,
}

/// The ID token's claims the OpenID Connect library does not name, such as the one the
/// authorized group is in.
#[derive(Debug, Deserialize, Serialize)]
struct OtherClaims(HashMap<String, serde_json::Value>);

impl AdditionalClaims for OtherClaims {}

type IdTokenFieldsWithOtherClaims = IdTokenFields<
    OtherClaims,
    EmptyExtraTokenFields,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJwsSigningAlgorithm,
>;

/// The library's core client, but for the ID token's other claims.
type Client = openidconnect::Client<
    OtherClaims,
    CoreAuthDisplay,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJsonWebKey,
    CoreAuthPrompt,
    StandardErrorResponse<CoreErrorResponseType>,
    StandardTokenResponse<IdTokenFieldsWithOtherClaims, CoreTokenType>,
    CoreTokenIntrospectionResponse,
    CoreRevocableToken,
    CoreRevocationErrorResponse,
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

/// Sends the request of the OpenID Connect library through the core's HTTP client.
async fn send(
    http: reqwest::Client,
    request: openidconnect::HttpRequest,
) -> Result<openidconnect::HttpResponse, reqwest::Error> {
    let response = http.execute(request.try_into()?).await?;
    let mut answer = openidconnect::http::Response::builder().status(response.status());
    for (name, value) in response.headers() {
        answer = answer.header(name, value);
    }
    let body = response.bytes().await?.to_vec();
    Ok(answer
        .body(body)
        .expect("a response with the provider's status and headers"))
}

/// Refuses a URL that is not https://, but for a server on this machine.
pub(crate) fn secure_unless_local(url: &str, variable: &str) -> anyhow::Result<()> {
    let parsed = url::Url::parse(url).with_context(|| format!("{variable} is not a URL"))?;
    let local = parsed.host_str().is_some_and(crate::imap::is_local);
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if local => Ok(()),
        _ => bail!("{variable} must be an https:// address (http:// only on this machine)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            issuer: Some("https://login.example.com/realms/staff".to_owned()),
            client_id: Some("helpdesk".to_owned()),
            client_secret: crate::secret::OidcClientSecret::given("invented-secret"),
            label: None,
            authorized_group: None,
            group_claim: "groups".to_owned(),
        }
    }

    #[test]
    fn the_authorized_group_is_read_from_the_groups_claim_unless_another_is_named() {
        let none = Config::from_settings(settings(), PUBLIC_URL)
            .unwrap()
            .unwrap();
        assert_eq!(none.authorized_group, None);
        let blank = Settings {
            authorized_group: Some("  ".to_owned()),
            ..settings()
        };
        let blank = Config::from_settings(blank, PUBLIC_URL).unwrap().unwrap();
        assert_eq!(blank.authorized_group, None);

        let groups = Settings {
            authorized_group: Some(" helpdesk-agents ".to_owned()),
            ..settings()
        };
        let groups = Config::from_settings(groups, PUBLIC_URL).unwrap().unwrap();
        assert_eq!(
            groups.authorized_group,
            Some(AuthorizedGroupClaim {
                claim: "groups".to_owned(),
                value: "helpdesk-agents".to_owned()
            })
        );

        let roles = Settings {
            authorized_group: Some("Helpdesk.Agent".to_owned()),
            group_claim: " roles ".to_owned(),
            ..settings()
        };
        let roles = Config::from_settings(roles, PUBLIC_URL).unwrap().unwrap();
        assert_eq!(
            roles.authorized_group,
            Some(AuthorizedGroupClaim {
                claim: "roles".to_owned(),
                value: "Helpdesk.Agent".to_owned()
            })
        );

        let no_claim = Settings {
            authorized_group: Some("Helpdesk.Agent".to_owned()),
            group_claim: " ".to_owned(),
            ..settings()
        };
        let error = Config::from_settings(no_claim, PUBLIC_URL).unwrap_err();
        assert!(
            format!("{error}").contains("HD_OIDC_GROUP_CLAIM"),
            "{error}"
        );
    }

    #[test]
    fn an_authorized_group_without_a_provider_is_a_partial_configuration() {
        let alone = Settings {
            issuer: None,
            client_id: None,
            client_secret: Default::default(),
            authorized_group: Some("helpdesk-agents".to_owned()),
            ..settings()
        };
        let error = Config::from_settings(alone, PUBLIC_URL).unwrap_err();
        assert!(format!("{error}").contains("HD_OIDC_ISSUER"), "{error}");
    }

    fn claims(json: serde_json::Value) -> OtherClaims {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn the_group_claim_holds_the_authorized_group_as_one_of_a_list_or_alone() {
        let rule = AuthorizedGroupClaim {
            claim: "roles".to_owned(),
            value: "Helpdesk.Agent".to_owned(),
        };
        let member = |json| rule.check(&claims(json));
        assert_eq!(
            member(serde_json::json!({"roles": ["Reader", "Helpdesk.Agent"]})),
            AuthorizedGroup::Member
        );
        assert_eq!(
            member(serde_json::json!({"roles": "Helpdesk.Agent"})),
            AuthorizedGroup::Member
        );
        for not in [
            serde_json::json!({"roles": ["Reader"]}),
            serde_json::json!({"roles": []}),
            serde_json::json!({"roles": ["helpdesk.agent"]}),
            serde_json::json!({"roles": "Helpdesk.Agents"}),
            serde_json::json!({"roles": {"Helpdesk.Agent": true}}),
            serde_json::json!({"roles": null}),
            serde_json::json!({"groups": ["Helpdesk.Agent"]}),
            serde_json::json!({}),
        ] {
            assert_eq!(member(not.clone()), AuthorizedGroup::NotMember, "{not}");
        }
    }

    #[test]
    fn a_refusal_s_log_tells_an_absent_claim_from_what_it_held() {
        let rule = AuthorizedGroupClaim {
            claim: "groups".to_owned(),
            value: "helpdesk-agents".to_owned(),
        };
        let held = |json| rule.held(&claims(json));
        assert_eq!(
            held(serde_json::json!({"roles": ["helpdesk-agents"]})),
            "nothing: the ID token has no such claim"
        );
        assert_eq!(
            held(serde_json::json!({"groups": ["/helpdesk-agents"]})),
            r#"["/helpdesk-agents"]"#
        );
        assert_eq!(held(serde_json::json!({"groups": []})), "[]");
        assert_eq!(held(serde_json::json!({"groups": null})), "null");
    }

    /// Every side the core has, and the one the tests add. A new side, such as the identity
    /// provider for requesters, is added here so that the test below checks it too.
    const SIDES: [Side; 3] = [AGENTS, REQUESTERS, other_side::SIDE];

    #[test]
    fn every_side_s_callback_is_under_where_its_browser_sets_out() {
        // The state cookie is sent under the begin path only: a callback elsewhere would never
        // get it back, and every sign-in would fail.
        for side in SIDES {
            let under = side
                .callback_path
                .strip_prefix(side.begin_path)
                .is_some_and(|rest| rest.starts_with('/'));
            assert!(under, "{side:?}");
        }
    }

    #[test]
    fn every_side_has_a_name_of_its_own() {
        // Sign-ins under way are told apart by it.
        for (n, side) in SIDES.iter().enumerate() {
            assert!(SIDES[n + 1..].iter().all(|other| other.name != side.name));
        }
    }

    fn portal_settings() -> PortalSettings {
        PortalSettings {
            issuer: Some("https://login.example.com/realms/customers".to_owned()),
            client_id: Some("portal".to_owned()),
            client_secret: crate::secret::PortalOidcClientSecret::given("invented-secret"),
            label: Some(" Brightfield Accounts ".to_owned()),
            authorized_group: None,
            group_claim: "groups".to_owned(),
        }
    }

    #[test]
    fn the_identity_provider_for_requesters_comes_back_to_the_portal() {
        let config = Config::from_portal_settings(portal_settings(), PUBLIC_URL)
            .unwrap()
            .unwrap();
        assert_eq!(config.side, REQUESTERS);
        assert_eq!(
            config.redirect.as_str(),
            "https://helpdesk.example.com/api/portal/identity-provider/callback"
        );
        assert_eq!(
            config.sign_in_page.as_str(),
            "https://helpdesk.example.com/portal/"
        );
        assert_eq!(config.label, "Brightfield Accounts");
        assert_eq!(config.authorized_group, None);

        let none = PortalSettings {
            issuer: None,
            client_id: None,
            client_secret: Default::default(),
            label: None,
            ..portal_settings()
        };
        assert!(
            Config::from_portal_settings(none, PUBLIC_URL)
                .unwrap()
                .is_none()
        );
        let partial = PortalSettings {
            client_id: None,
            ..portal_settings()
        };
        let error = Config::from_portal_settings(partial, PUBLIC_URL)
            .unwrap_err()
            .to_string();
        assert!(error.contains("HD_PORTAL_OIDC_CLIENT_ID"), "{error}");
        let error = Config::from_portal_settings(portal_settings(), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("HD_PUBLIC_URL"), "{error}");
    }

    #[test]
    fn the_identity_provider_for_requesters_takes_its_own_authorized_group() {
        let roles = PortalSettings {
            authorized_group: Some(" brightfield-staff ".to_owned()),
            group_claim: " roles ".to_owned(),
            ..portal_settings()
        };
        let config = Config::from_portal_settings(roles, PUBLIC_URL)
            .unwrap()
            .unwrap();
        assert_eq!(
            config.authorized_group,
            Some(AuthorizedGroupClaim {
                claim: "roles".to_owned(),
                value: "brightfield-staff".to_owned()
            })
        );
        let no_claim = PortalSettings {
            authorized_group: Some("brightfield-staff".to_owned()),
            group_claim: " ".to_owned(),
            ..portal_settings()
        };
        let error = Config::from_portal_settings(no_claim, PUBLIC_URL)
            .unwrap_err()
            .to_string();
        assert!(error.contains("HD_PORTAL_OIDC_GROUP_CLAIM"), "{error}");
        // A group alone configures nothing: it is a provider configured in part.
        let alone = PortalSettings {
            issuer: None,
            client_id: None,
            client_secret: Default::default(),
            authorized_group: Some("brightfield-staff".to_owned()),
            ..portal_settings()
        };
        let error = Config::from_portal_settings(alone, PUBLIC_URL)
            .unwrap_err()
            .to_string();
        assert!(error.contains("HD_PORTAL_OIDC_ISSUER"), "{error}");
    }

    const PUBLIC_URL: Option<&str> = Some("https://helpdesk.example.com/");

    #[test]
    fn without_an_issuer_client_or_secret_there_is_no_provider() {
        let none = Settings {
            issuer: None,
            client_id: None,
            client_secret: Default::default(),
            ..settings()
        };
        assert!(Config::from_settings(none, PUBLIC_URL).unwrap().is_none());
    }

    #[test]
    fn a_configured_provider_redirects_back_to_the_public_url() {
        let config = Config::from_settings(settings(), PUBLIC_URL)
            .unwrap()
            .unwrap();
        assert_eq!(
            config.issuer.as_str(),
            "https://login.example.com/realms/staff"
        );
        assert_eq!(
            config.redirect.as_str(),
            "https://helpdesk.example.com/api/session/identity-provider/callback"
        );
        assert_eq!(config.label, "OpenID Connect");
        assert!(!format!("{config:?}").contains("invented-secret"));
    }

    #[test]
    fn a_partial_configuration_is_refused() {
        let error = Config::from_settings(
            Settings {
                client_id: None,
                ..settings()
            },
            PUBLIC_URL,
        )
        .unwrap_err();
        assert!(format!("{error}").contains("HD_OIDC_CLIENT_ID"), "{error}");
        let error = Config::from_settings(settings(), None).unwrap_err();
        assert!(format!("{error}").contains("HD_PUBLIC_URL"), "{error}");
    }

    #[test]
    fn plain_http_is_accepted_only_on_this_machine() {
        assert!(
            Config::from_settings(
                Settings {
                    issuer: Some("http://login.example.com/realms/staff".to_owned()),
                    ..settings()
                },
                PUBLIC_URL
            )
            .is_err()
        );
        assert!(Config::from_settings(settings(), Some("http://helpdesk.example.com")).is_err());
        let local = Settings {
            issuer: Some("http://127.0.0.1:55080/realms/helpdesk".to_owned()),
            ..settings()
        };
        assert!(
            Config::from_settings(local, Some("http://localhost:5173"))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn the_client_secret_comes_from_the_environment_or_a_file() {
        let dir = std::env::temp_dir().join(format!("hd-oidc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("client-secret");
        std::fs::write(&file, "secret-from-a-file\n").unwrap();
        let from_file = Settings {
            client_secret: crate::secret::OidcClientSecret::from_file(file.clone()),
            ..settings()
        };
        let config = Config::from_settings(from_file, PUBLIC_URL)
            .unwrap()
            .unwrap();
        assert_eq!(config.client_secret.secret(), "secret-from-a-file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_label_is_trimmed() {
        let config = Config::from_settings(
            Settings {
                label: Some(" Northgate ".to_owned()),
                ..settings()
            },
            PUBLIC_URL,
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.label, "Northgate");
    }

    #[test]
    fn another_side_s_provider_comes_back_to_that_side_s_places() {
        let config = Config::new(
            other_side::SIDE,
            other_side::given("https://login.example.com/realms/customers"),
            PUBLIC_URL,
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.side, other_side::SIDE);
        assert_eq!(
            config.redirect.as_str(),
            "https://helpdesk.example.com/api/other/identity-provider/callback"
        );
        assert_eq!(
            config.sign_in_page.as_str(),
            "https://helpdesk.example.com/other/"
        );
        assert!(!format!("{config:?}").contains("invented-secret"));
    }

    #[test]
    fn another_side_s_settings_are_refused_in_that_side_s_variables() {
        let given = other_side::given;
        let issuer = "https://login.example.com/realms/customers";
        let refused = |settings, public_url| {
            Config::new(other_side::SIDE, settings, public_url)
                .unwrap_err()
                .to_string()
        };

        let partial = refused(
            Given {
                client_id: None,
                client_secret: None,
                ..given(issuer)
            },
            PUBLIC_URL,
        );
        assert!(partial.contains("HD_OTHER_OIDC_CLIENT_ID"), "{partial}");
        assert!(
            partial.contains("HD_OTHER_OIDC_CLIENT_SECRET (or HD_OTHER_OIDC_CLIENT_SECRET_FILE)"),
            "{partial}"
        );
        let alone = refused(
            Given {
                issuer: None,
                client_id: None,
                client_secret: None,
                authorized_group: Some("brightfield-staff".to_owned()),
                ..given(issuer)
            },
            PUBLIC_URL,
        );
        assert!(alone.contains("HD_OTHER_OIDC_ISSUER"), "{alone}");
        let plain = refused(
            given("http://login.example.com/realms/customers"),
            PUBLIC_URL,
        );
        assert!(plain.contains("HD_OTHER_OIDC_ISSUER must be"), "{plain}");
        let no_claim = refused(
            Given {
                authorized_group: Some("brightfield-staff".to_owned()),
                group_claim: " ".to_owned(),
                ..given(issuer)
            },
            PUBLIC_URL,
        );
        assert!(no_claim.contains("HD_OTHER_OIDC_GROUP_CLAIM"), "{no_claim}");
        // The core's public URL is the same for every side.
        let no_public_url = refused(given(issuer), None);
        assert!(no_public_url.contains("HD_PUBLIC_URL"), "{no_public_url}");

        for said in [partial, alone, plain, no_claim, no_public_url] {
            assert!(!said.contains("HD_OIDC_"), "{said}");
            assert!(!said.contains("invented-secret"), "{said}");
        }
    }
}
