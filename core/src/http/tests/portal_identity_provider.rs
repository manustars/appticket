//! Requesters sign in to the portal through the identity provider for requesters, recognised by
//! the same rules as a link's address: by verified address the first time, by the provider's
//! stable identifier afterwards (docs/domain-rules.md, "Portal"; ADR 0017). The linking is tested
//! with the claims fed to it; the whole round trip against the development Keycloak.

use axum::http::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_sessions::signed_out;
use super::{Client, Logs};
use crate::http::AppState;
use crate::identities::{AuthorizedGroup, Identity};
use crate::portal::{Language, ProviderRefusal};
use crate::testing;

const ISSUER: &str = "https://login.example.com/realms/customers";

/// What the provider says of the person `subject`.
fn identity(subject: &str, email: &str, verified: bool, name: &str) -> Identity {
    Identity {
        issuer: ISSUER.to_owned(),
        subject: subject.to_owned(),
        email: Some(email.to_owned()),
        email_verified: verified,
        name: Some(name.to_owned()),
        authorized_group: AuthorizedGroup::NotConfigured,
        id_token: None,
    }
}

/// Signs in to the portal as the provider says, from a browser in `language`: a browser signed in
/// to the portal, or why not.
async fn through(
    db: &PgPool,
    identity: &Identity,
    language: Language,
) -> Result<Client, ProviderRefusal> {
    let signed_in =
        crate::portal::sign_in_through_provider(db, identity, language, crate::auth::tests::now())
            .await
            .unwrap()?;
    Ok(Client::with_cookie(
        AppState::for_tests(db),
        &format!("{}={signed_in}", crate::portal::SESSION_COOKIE),
    ))
}

/// As [`through`], from a browser in English.
async fn sign_in(db: &PgPool, identity: &Identity) -> Result<Client, ProviderRefusal> {
    through(db, identity, Language::En).await
}

/// The requester signed in, as the portal shows them: name, address, customer, language.
async fn session(portal: &Client) -> (Value, Value, Value, Value) {
    let session = portal.get("/api/portal/session").await;
    (
        session["name"].clone(),
        session["address"].clone(),
        session["customer"].clone(),
        session["language"].clone(),
    )
}

/// Brightfield, and Ada Fenwright, its requester with the address `ada@brightfield.test`.
async fn brightfield_with_ada(db: &PgPool) -> (Uuid, Uuid) {
    let brightfield = testing::customer(db, "Brightfield").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    sqlx::query("UPDATE requesters SET name = 'Ada Fenwright' WHERE id = $1")
        .bind(ada)
        .execute(db)
        .await
        .unwrap();
    (brightfield, ada)
}

/// Oakmont, with the mail domain `oakmont.test` registered by an agent; returns its id and the
/// agent, an Administrator.
async fn oakmont_with_domain(db: &PgPool) -> (Uuid, Client) {
    let oakmont = testing::customer(db, "Oakmont").await;
    let agent = Client::new(db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/domains"),
            Some(json!({"domain": "oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    (oakmont, agent)
}

/// The requesters of `customer` as agents see them: their name and addresses.
async fn requesters_of(agent: &Client, customer: Uuid) -> Vec<(Value, Value)> {
    let detail = agent.get(&format!("/api/customers/{customer}")).await;
    let mut requesters: Vec<(Value, Value)> = detail["requester_list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["name"].clone(), r["addresses"].clone()))
        .collect();
    requesters.sort_by_key(|(_, addresses)| addresses.to_string());
    requesters
}

/// The requester's page, as an agent reads it.
async fn page(agent: &Client, requester: Uuid) -> Value {
    agent.get(&format!("/api/requesters/{requester}")).await
}

/// Does as an agent who manages customers, expecting it done.
async fn as_agent(agent: &Client, method: &str, uri: &str, body: Option<Value>) {
    let (status, answer) = agent.call(method, uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {answer}");
}

#[sqlx::test]
async fn a_verified_address_of_a_requester_signs_them_in_without_changing_them(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db).await;
    assert_eq!(page(&agent, ada).await["portal_signed_in_at"], Value::Null);

    // The provider knows her by another name, and writes her address otherwise.
    let at_provider = identity("sub-ada", " Ada@Brightfield.test ", true, "Ada F. Other");
    let portal = through(&db, &at_provider, Language::It).await.unwrap();
    assert_eq!(
        session(&portal).await,
        (
            json!("Ada Fenwright"),
            json!("ada@brightfield.test"),
            json!("Brightfield"),
            json!("it")
        )
    );
    let seen = page(&agent, ada).await;
    assert_eq!(seen["name"], "Ada Fenwright");
    assert_eq!(seen["addresses"], json!(["ada@brightfield.test"]));
    assert!(seen["portal_signed_in_at"].is_string(), "{seen}");

    // Her language, once she has one, stays hers whatever the browser speaks.
    let again = through(&db, &at_provider, Language::En).await.unwrap();
    assert_eq!(session(&again).await.3, json!("it"));
}

#[sqlx::test]
async fn a_registered_domain_makes_a_requester_with_the_provider_s_name(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let eli = identity("sub-eli", "Eli.Brook@Oakmont.test", true, " Eli Brook ");
    let portal = sign_in(&db, &eli).await.unwrap();
    assert_eq!(
        session(&portal).await,
        (
            json!("Eli Brook"),
            json!("eli.brook@oakmont.test"),
            json!("Oakmont"),
            json!("en")
        )
    );
    let made = vec![(json!("Eli Brook"), json!(["eli.brook@oakmont.test"]))];
    assert_eq!(requesters_of(&agent, oakmont).await, made);

    // Later sign-ins find the same requester.
    sign_in(&db, &eli).await.unwrap();
    assert_eq!(requesters_of(&agent, oakmont).await, made);

    // Without a name from the provider, the requester is made without one.
    let nameless = Identity {
        name: None,
        ..identity("sub-ivo", "ivo@oakmont.test", true, "")
    };
    let portal = sign_in(&db, &nameless).await.unwrap();
    assert_eq!(session(&portal).await.0, Value::Null);
}

/// Anything else is refused, and nobody is made or changed: an address of nobody on no registered
/// domain, one the provider has not verified, none at all, a departed requester's, and an
/// offboarded customer's requester's or domain's.
#[sqlx::test]
async fn whoever_the_rules_do_not_recognise_is_refused(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    testing::requester(&db, oakmont, "eli@oakmont.test").await;
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{ada}/depart"),
        None,
    )
    .await;
    as_agent(
        &agent,
        "POST",
        &format!("/api/customers/{oakmont}/offboard"),
        None,
    )
    .await;

    for (refused, why) in [
        (
            identity("sub-rafe", "rafe@elsewhere.test", true, "Rafe Holt"),
            ProviderRefusal::UnknownAddress,
        ),
        (
            identity("sub-kim", "kim@brightfield.test", false, "Kim"),
            ProviderRefusal::AddressNotVerified,
        ),
        (
            Identity {
                email: None,
                ..identity("sub-kim", "", true, "Kim")
            },
            ProviderRefusal::NoAddress,
        ),
        (
            identity("sub-kim", "not an address", true, "Kim"),
            ProviderRefusal::NoAddress,
        ),
        (
            identity("sub-ada", "ada@brightfield.test", true, "Ada"),
            ProviderRefusal::DepartedOrOffboarded,
        ),
        (
            identity("sub-eli", "eli@oakmont.test", true, "Eli"),
            ProviderRefusal::DepartedOrOffboarded,
        ),
        (
            identity("sub-ivo", "ivo@oakmont.test", true, "Ivo"),
            ProviderRefusal::UnknownAddress,
        ),
    ] {
        assert_eq!(sign_in(&db, &refused).await.err(), Some(why), "{refused:?}");
    }
    assert!(page(&agent, ada).await["departed_at"].is_string());
    assert_eq!(page(&agent, kim).await["portal_signed_in_at"], Value::Null);
    assert_eq!(
        requesters_of(&agent, oakmont).await,
        vec![(Value::Null, json!(["eli@oakmont.test"]))]
    );
    // Kim, whose address was not verified, is not linked either: verified, it links her now.
    let kim_verified = identity("sub-kim", "kim@brightfield.test", true, "Kim");
    sign_in(&db, &kim_verified).await.unwrap();
}

/// With an authorized group configured, someone the provider does not put in it is refused at
/// every sign-in, the first and the later ones, and nobody is linked or made; being in it lets in
/// only whom the rules let in, and makes no requester the rules would not make.
#[sqlx::test]
async fn the_authorized_group_is_checked_at_every_sign_in(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let in_group = |identity: Identity, group| Identity {
        authorized_group: group,
        ..identity
    };
    let ada_at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    let eli_at_provider = identity("sub-eli", "eli@oakmont.test", true, "Eli Brook");

    // Not in the group: refused before the first sign-in links or makes anyone.
    for refused in [&ada_at_provider, &eli_at_provider] {
        assert_eq!(
            sign_in(&db, &in_group(refused.clone(), AuthorizedGroup::NotMember))
                .await
                .err(),
            Some(ProviderRefusal::NotInAuthorizedGroup),
            "{refused:?}"
        );
    }
    assert_eq!(page(&agent, ada).await["portal_signed_in_at"], Value::Null);
    assert_eq!(requesters_of(&agent, oakmont).await, vec![]);

    // In the group: the rules decide, as without one.
    let portal = sign_in(
        &db,
        &in_group(ada_at_provider.clone(), AuthorizedGroup::Member),
    )
    .await
    .unwrap();
    assert_eq!(session(&portal).await.1, json!("ada@brightfield.test"));
    let rafe = identity("sub-rafe", "rafe@elsewhere.test", true, "Rafe Holt");
    assert_eq!(
        sign_in(&db, &in_group(rafe, AuthorizedGroup::Member))
            .await
            .err(),
        Some(ProviderRefusal::UnknownAddress)
    );

    // Linked, and taken out of the group since: refused all the same.
    assert_eq!(
        sign_in(&db, &in_group(ada_at_provider, AuthorizedGroup::NotMember))
            .await
            .err(),
        Some(ProviderRefusal::NotInAuthorizedGroup)
    );
}

/// After the first sign-in the requester is found by the provider's identifier, whatever address
/// and name the provider then gives, so that changing their address there does not lock them out;
/// the provider changes none of their details and makes nobody. The address they sign in with,
/// which replies to the tickets they open in the portal go to, is always one of theirs: the
/// provider's when it is verified and theirs, else the one the identity was linked by while it is
/// theirs, else the first of theirs registered.
#[sqlx::test]
async fn later_sign_ins_find_the_requester_by_the_identifier(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    // Linked by the second of her addresses.
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{ada}/addresses"),
        Some(json!({"address": "ada.desk@brightfield.test"})),
    )
    .await;
    sign_in(
        &db,
        &identity("sub-ada", "ada.desk@brightfield.test", true, "Ada"),
    )
    .await
    .unwrap();

    // Another of her addresses, with another name.
    let renamed = identity("sub-ada", "ada@brightfield.test", true, "Ada Desk");
    let portal = sign_in(&db, &renamed).await.unwrap();
    assert_eq!(
        session(&portal).await,
        (
            json!("Ada Fenwright"),
            json!("ada@brightfield.test"),
            json!("Brightfield"),
            json!("en")
        )
    );

    // Addresses that are not hers, or not verified, or none: still Ada, with the address the
    // identity was linked by.
    for later in [
        // Changed at the provider.
        identity("sub-ada", "ada.f@brightfield.test", true, "Ada"),
        // Another requester's: never theirs.
        identity("sub-ada", "kim@brightfield.test", true, "Ada"),
        // An address of nobody on a registered domain: nobody is made, no address is added.
        identity("sub-ada", "ada@oakmont.test", true, "Ada"),
        identity("sub-ada", "ada@elsewhere.test", true, "Ada"),
        // Hers, but not verified; or neither.
        identity("sub-ada", "ada@brightfield.test", false, "Ada"),
        identity("sub-ada", "ada.f@brightfield.test", false, "Ada"),
        Identity {
            email: None,
            ..identity("sub-ada", "", true, "Ada")
        },
    ] {
        let portal = sign_in(&db, &later).await.unwrap();
        assert_eq!(
            session(&portal).await.1,
            json!("ada.desk@brightfield.test"),
            "{later:?}"
        );
    }
    assert!(requesters_of(&agent, oakmont).await.is_empty());
    assert_eq!(page(&agent, kim).await["portal_signed_in_at"], Value::Null);
    let seen = page(&agent, ada).await;
    assert_eq!(seen["name"], "Ada Fenwright");
    assert_eq!(
        seen["addresses"],
        json!(["ada@brightfield.test", "ada.desk@brightfield.test"])
    );

    // The address she was linked by now Kim's: the provider giving it still signs in Ada, with
    // the first of her addresses registered.
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{ada}/addresses"),
        Some(json!({"address": "ada.home@brightfield.test"})),
    )
    .await;
    as_agent(
        &agent,
        "DELETE",
        &format!("/api/requesters/{ada}/addresses/ada.desk@brightfield.test"),
        None,
    )
    .await;
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{kim}/addresses"),
        Some(json!({"address": "ada.desk@brightfield.test"})),
    )
    .await;
    let linked_by = identity("sub-ada", "ada.desk@brightfield.test", true, "Ada");
    let portal = sign_in(&db, &linked_by).await.unwrap();
    assert_eq!(
        session(&portal).await,
        (
            json!("Ada Fenwright"),
            json!("ada@brightfield.test"),
            json!("Brightfield"),
            json!("en")
        )
    );
    assert_eq!(page(&agent, kim).await["portal_signed_in_at"], Value::Null);
}

/// A requester linked to one identity of the provider is not linked to another by their address,
/// as for agents.
#[sqlx::test]
async fn a_linked_requester_is_not_linked_again(db: PgPool) {
    brightfield_with_ada(&db).await;
    sign_in(
        &db,
        &identity("sub-ada", "ada@brightfield.test", true, "Ada"),
    )
    .await
    .unwrap();
    let other = identity("sub-impostor", "ada@brightfield.test", true, "Ada");
    assert_eq!(
        sign_in(&db, &other).await.err(),
        Some(ProviderRefusal::LinkedToAnotherIdentity)
    );
    // The first identity still signs her in.
    sign_in(
        &db,
        &identity("sub-ada", "ada@brightfield.test", true, "Ada"),
    )
    .await
    .unwrap();
}

/// A linked requester who departs is refused, whatever address the provider gives, and stays
/// departed; their identity is not linked to whoever their address passes to.
#[sqlx::test]
async fn a_linked_requester_who_departs_is_refused(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db).await;
    let ada_at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    let portal = sign_in(&db, &ada_at_provider).await.unwrap();
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{ada}/depart"),
        None,
    )
    .await;
    assert_eq!(
        portal.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    for refused in [
        ada_at_provider.clone(),
        identity("sub-ada", "ada.f@brightfield.test", true, "Ada"),
    ] {
        assert_eq!(
            sign_in(&db, &refused).await.err(),
            Some(ProviderRefusal::DepartedOrOffboarded),
            "{refused:?}"
        );
    }
    assert!(page(&agent, ada).await["departed_at"].is_string());

    // She joined Oakmont, keeping her address: the identity still leads to the departed requester.
    let oakmont = testing::customer(&db, "Oakmont").await;
    as_agent(
        &agent,
        "POST",
        &format!("/api/customers/{oakmont}/requesters"),
        Some(json!({"email": "ada@brightfield.test", "name": "Ada Fenwright"})),
    )
    .await;
    assert_eq!(
        sign_in(&db, &ada_at_provider).await.err(),
        Some(ProviderRefusal::DepartedOrOffboarded)
    );
}

/// A linked requester whose customer is offboarded is refused, whatever address the provider
/// gives.
#[sqlx::test]
async fn a_linked_requester_of_an_offboarded_customer_is_refused(db: PgPool) {
    let (brightfield, _) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db).await;
    let ada_at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    sign_in(&db, &ada_at_provider).await.unwrap();
    as_agent(
        &agent,
        "POST",
        &format!("/api/customers/{brightfield}/offboard"),
        None,
    )
    .await;
    for refused in [
        ada_at_provider,
        identity("sub-ada", "ada.f@brightfield.test", true, "Ada"),
    ] {
        assert_eq!(
            sign_in(&db, &refused).await.err(),
            Some(ProviderRefusal::DepartedOrOffboarded),
            "{refused:?}"
        );
    }
}

/// A requester merged into another passes their identity to the requester that remains, so that
/// the person still signs in after changing their address at the provider: the merge neither
/// makes a requester again of a registered domain nor locks them out.
#[sqlx::test]
async fn after_a_merge_the_identity_signs_in_as_the_requester_that_remains(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let agent = Client::new(&db).await;
    as_agent(
        &agent,
        "POST",
        &format!("/api/customers/{brightfield}/domains"),
        Some(json!({"domain": "brightfield.test"})),
    )
    .await;
    sign_in(
        &db,
        &identity("sub-ada", "ada@brightfield.test", true, "Ada"),
    )
    .await
    .unwrap();
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{kim}/merge"),
        Some(json!({"requester_id": ada})),
    )
    .await;
    let changed = identity("sub-ada", "ada.new@brightfield.test", true, "Ada");
    let portal = sign_in(&db, &changed).await.unwrap();
    let session = portal.get("/api/portal/session").await;
    assert_eq!(session["address"], "ada@brightfield.test");
    assert!(page(&agent, kim).await["portal_signed_in_at"].is_string());
    assert_eq!(
        requesters_of(&agent, brightfield).await,
        vec![(
            json!("Ada Fenwright"),
            json!(["kim@brightfield.test", "ada@brightfield.test"])
        )]
    );
}

/// A requester merged into one with an identity of the same provider loses theirs: the requester
/// that remains keeps their own, and the other identity is linked again only by the first
/// sign-in's rules, which refuse it as the requester has one.
#[sqlx::test]
async fn a_merge_into_a_requester_with_an_identity_keeps_theirs(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let agent = Client::new(&db).await;
    let ada_at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    let kim_at_provider = identity("sub-kim", "kim@brightfield.test", true, "Kim");
    sign_in(&db, &ada_at_provider).await.unwrap();
    sign_in(&db, &kim_at_provider).await.unwrap();
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{kim}/merge"),
        Some(json!({"requester_id": ada})),
    )
    .await;
    let changed = identity("sub-kim", "kim.new@brightfield.test", true, "Kim");
    let portal = sign_in(&db, &changed).await.unwrap();
    assert_eq!(session(&portal).await.1, json!("kim@brightfield.test"));
    assert_eq!(
        sign_in(&db, &ada_at_provider).await.err(),
        Some(ProviderRefusal::LinkedToAnotherIdentity)
    );
}

/// Moved to another customer, a linked requester signs in to the portal of that customer.
#[sqlx::test]
async fn a_moved_requester_signs_in_with_their_new_customer(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let agent = Client::new(&db).await;
    let ada_at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    sign_in(&db, &ada_at_provider).await.unwrap();
    as_agent(
        &agent,
        "POST",
        &format!("/api/requesters/{ada}/move"),
        Some(json!({"customer_id": oakmont})),
    )
    .await;
    let portal = sign_in(&db, &ada_at_provider).await.unwrap();
    assert_eq!(session(&portal).await.2, json!("Oakmont"));
}

/// First sign-ins of one identity at the same moment, for an address of a registered domain, make
/// one requester, whom each signs in as.
#[sqlx::test]
async fn first_sign_ins_at_once_make_one_requester(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let eli = identity("sub-eli", "eli@oakmont.test", true, "Eli Brook");
    // Connections open beforehand, so that the sign-ins run side by side.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect_with((*db.connect_options()).clone())
        .await
        .unwrap();
    let open = futures_util::future::try_join_all((0..8).map(|_| pool.acquire()))
        .await
        .unwrap();
    drop(open);
    let attempts = (0..8).map(|_| {
        let (db, eli) = (pool.clone(), eli.clone());
        async move {
            crate::portal::sign_in_through_provider(
                &db,
                &eli,
                Language::En,
                crate::auth::tests::now(),
            )
            .await
            .unwrap()
        }
    });
    let answers = futures_util::future::join_all(attempts).await;
    pool.close().await;
    for answer in answers {
        assert!(answer.is_ok(), "{answer:?}");
    }
    assert_eq!(
        requesters_of(&agent, oakmont).await,
        vec![(json!("Eli Brook"), json!(["eli@oakmont.test"]))]
    );
}

/// A sign-in while the requester's customer is being offboarded leaves no live session: the
/// offboarding waits for the session and ends it, as for a link.
#[sqlx::test]
async fn a_sign_in_while_the_customer_is_offboarded_leaves_no_session(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        sign_in_while_the_customer_is_offboarded(db, false),
    )
    .await
    .expect("the sign-in and the offboarding did not end in time");
}

/// As [`a_sign_in_while_the_customer_is_offboarded_leaves_no_session`], for a later sign-in, found
/// by the identifier.
#[sqlx::test]
async fn a_later_sign_in_while_the_customer_is_offboarded_leaves_no_session(db: PgPool) {
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        sign_in_while_the_customer_is_offboarded(db, true),
    )
    .await
    .expect("the sign-in and the offboarding did not end in time");
}

/// Ada signs in while Brightfield is offboarded, for the first time or, `linked`, again with an
/// address changed at the provider.
async fn sign_in_while_the_customer_is_offboarded(db: PgPool, linked: bool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db).await;
    let mut at_provider = identity("sub-ada", "ada@brightfield.test", true, "Ada");
    if linked {
        sign_in(&db, &at_provider).await.unwrap();
        at_provider.email = Some("ada.f@brightfield.test".to_owned());
    }

    // Another change holds Ada, so that the sign-in waits for her once it has her customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada)
        .execute(&mut *holding)
        .await
        .unwrap();
    let signing_in = tokio::spawn({
        let db = db.clone();
        async move { sign_in(&db, &at_provider).await }
    });
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the sign-in did not wait for Ada"
    );
    let offboarding = tokio::spawn(async move {
        agent
            .call(
                "POST",
                &format!("/api/customers/{brightfield}/offboard"),
                None,
            )
            .await
    });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the offboarding did not wait for the sign-in"
    );
    holding.commit().await.unwrap();

    let signed_in = signing_in.await.unwrap();
    let (offboarded, why) = offboarding.await.unwrap();
    assert_eq!(offboarded, StatusCode::NO_CONTENT, "{why}");
    let portal = signed_in.expect("signed in before the offboarding");
    assert_eq!(
        portal.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// Ada, with the address `ada@home.test` too, signed in to the portal through the provider at
/// [`ISSUER`] with that one, and with a link sent to it: the two browsers.
async fn ada_from_home(db: &PgPool, agent: &Client, ada: Uuid) -> (Client, Client) {
    as_agent(
        agent,
        "POST",
        &format!("/api/requesters/{ada}/addresses"),
        Some(json!({"address": "ada@home.test"})),
    )
    .await;
    let through = sign_in(db, &identity("sub-ada", "ada@home.test", true, "Ada"))
        .await
        .unwrap();
    assert_eq!(session(&through).await.1, json!("ada@home.test"));
    (through, Client::requester(db, "ada@home.test").await)
}

/// A session opened through the provider with an address since removed stays, as the identity
/// linked there leads to the requester whatever their address: it goes on with the address they
/// would sign in with now, which what they write in the portal comes from. One opened with a link
/// ends.
#[sqlx::test]
async fn a_linked_identity_keeps_its_session_when_the_address_is_removed(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db)
        .await
        .in_state(with_provider(AppState::for_tests(&db), ISSUER));
    let ticket = testing::ticket(&db, brightfield, Some(ada), "<printer@brightfield.test>").await;
    let (through, by_link) = ada_from_home(&db, &agent, ada).await;

    as_agent(
        &agent,
        "DELETE",
        &format!("/api/requesters/{ada}/addresses/ada@home.test"),
        None,
    )
    .await;
    assert_eq!(
        by_link.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    assert_eq!(session(&through).await.1, json!("ada@brightfield.test"));
    as_agent(
        &through,
        "POST",
        &format!("/api/portal/tickets/{ticket}/messages"),
        Some(json!({"body": "Still jammed."})),
    )
    .await;
    let seen = agent.get(&format!("/api/tickets/{ticket}")).await;
    let written = seen["timeline"].as_array().unwrap().last().unwrap();
    assert_eq!(written["body_text"], "Still jammed.", "{seen}");
    assert_eq!(written["from_address"], "ada@brightfield.test");
}

/// The session goes on with the address the identity was linked by while that is the requester's,
/// before the first of theirs registered, as at a sign-in there.
#[sqlx::test]
async fn a_session_kept_goes_on_with_the_address_the_identity_was_linked_by(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db)
        .await
        .in_state(with_provider(AppState::for_tests(&db), ISSUER));
    let addresses = format!("/api/requesters/{ada}/addresses");
    let desk = json!({"address": "ada.desk@brightfield.test"});
    as_agent(&agent, "POST", &addresses, Some(desk)).await;
    let linked_by = identity("sub-ada", "ada.desk@brightfield.test", true, "Ada");
    sign_in(&db, &linked_by).await.unwrap();
    let (through, _) = ada_from_home(&db, &agent, ada).await;
    let home = format!("{addresses}/ada@home.test");
    as_agent(&agent, "DELETE", &home, None).await;
    assert_eq!(
        session(&through).await.1,
        json!("ada.desk@brightfield.test")
    );
}

/// What a requester was writing in the portal, a message or a new ticket, as the address their
/// session was opened with is removed: a session that goes on writes it, from the address it goes on
/// with, and one that ended is signed out and writes nothing.
#[sqlx::test]
async fn what_is_written_as_the_address_is_removed_goes_by_the_session(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        write_as_the_address_is_removed(db),
    )
    .await
    .expect("the writing and the removal did not end in time");
}

async fn write_as_the_address_is_removed(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let agent = std::sync::Arc::new(
        Client::new(&db)
            .await
            .in_state(with_provider(AppState::for_tests(&db), ISSUER)),
    );
    let ticket = testing::ticket(&db, brightfield, Some(ada), "<printer@brightfield.test>").await;
    let topic = json!({"names": {"en": "Printing", "it": "Stampa"}, "requesters_see": true});
    let (status, topic) = agent.call("POST", "/api/topics", Some(topic)).await;
    assert_eq!(status, StatusCode::CREATED, "{topic}");
    let new = json!({"title": "Out of toner", "message": "Black.", "topic_id": topic["id"]});
    for (uri, new, body) in [
        (
            format!("/api/portal/tickets/{ticket}/messages"),
            json!({"body": "Still jammed."}),
            "Still jammed.",
        ),
        ("/api/portal/tickets".to_owned(), new, "Black."),
    ] {
        let (through, by_link) = ada_from_home(&db, &agent, ada).await;
        // The address held, the removal waits for it once it has Brightfield and Ada, and what is
        // written waits for the removal.
        let mut holding = db.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM requester_addresses WHERE address = 'ada@home.test' FOR UPDATE")
            .execute(&mut *holding)
            .await
            .unwrap();
        let removing = tokio::spawn({
            let agent = agent.clone();
            let uri = format!("/api/requesters/{ada}/addresses/ada@home.test");
            async move { agent.call("DELETE", &uri, None).await }
        });
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        let [kept, ended] = [through, by_link].map(|browser| {
            let (uri, new) = (uri.clone(), new.clone());
            tokio::spawn(async move { browser.call("POST", &uri, Some(new)).await })
        });
        assert!(
            testing::statements_wait_for_locks(&db, 3).await,
            "{uri}: what was written did not wait for the removal"
        );
        holding.commit().await.unwrap();

        let (removed, why) = removing.await.unwrap();
        assert_eq!(removed, StatusCode::NO_CONTENT, "{why}");
        assert_eq!(ended.await.unwrap(), signed_out(), "{uri}");
        let (status, answer) = kept.await.unwrap();
        assert_eq!(status, StatusCode::CREATED, "{uri}: {answer}");
        let number = &answer["number"];
        let seen = agent.get(&format!("/api/tickets/{number}")).await;
        let written = seen["timeline"].as_array().unwrap().last().unwrap();
        assert_eq!(written["body_text"], body, "{seen}");
        assert_eq!(written["from_address"], "ada@brightfield.test");
    }
}

/// Without an identity linked at the provider configured now, such as after the installation
/// changed or removed it, nothing but the address led to the requester: a session opened through
/// the earlier provider ends when its address is removed.
#[sqlx::test]
async fn a_session_without_an_identity_at_the_provider_ends_with_its_address(db: PgPool) {
    let (_, ada) = brightfield_with_ada(&db).await;
    let mut agent = Client::new(&db).await;
    let without = AppState::for_tests(&db);
    let another = with_provider(
        AppState::for_tests(&db),
        "https://login.example.com/realms/others",
    );
    for now in [without, another] {
        agent = agent.in_state(now);
        let (through, by_link) = ada_from_home(&db, &agent, ada).await;
        as_agent(
            &agent,
            "DELETE",
            &format!("/api/requesters/{ada}/addresses/ada@home.test"),
            None,
        )
        .await;
        for browser in [through, by_link] {
            assert_eq!(
                browser.call("GET", "/api/portal/session", None).await,
                signed_out()
            );
        }
    }
}

/// An address removed while its requester signs in with it through the provider: a sign-in that
/// comes first keeps its session, now linked, with another address of theirs; one that waits for
/// the removal finds the address no longer theirs, and is refused at the first sign-in, while a
/// linked one signs in with another address of theirs.
#[sqlx::test]
async fn an_address_removed_during_a_sign_in_opens_no_session_with_it(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        remove_an_address_during_a_sign_in(db),
    )
    .await
    .expect("the sign-in and the removal did not end in time");
}

async fn remove_an_address_during_a_sign_in(db: PgPool) {
    let (brightfield, _) = brightfield_with_ada(&db).await;
    let agent = std::sync::Arc::new(
        Client::new(&db)
            .await
            .in_state(with_provider(AppState::for_tests(&db), ISSUER)),
    );
    for (who, linked, signed_in_first) in [
        ("kim", false, true),
        ("lea", false, false),
        ("noa", true, true),
        ("pia", true, false),
    ] {
        let work = format!("{who}@brightfield.test");
        let home = format!("{who}@home.test");
        let requester = testing::requester(&db, brightfield, &work).await;
        let addresses = format!("/api/requesters/{requester}/addresses");
        as_agent(&agent, "POST", &addresses, Some(json!({"address": home}))).await;
        let at_provider = identity(&format!("sub-{who}"), &home, true, who);
        if linked {
            sign_in(&db, &at_provider).await.unwrap();
        }

        // The requester held, the sign-in waits for them once it has their customer, and the
        // removal for the sign-in; the address held, the removal waits for it once it has both,
        // and the sign-in for the removal.
        let mut holding = db.begin().await.unwrap();
        let held = if signed_in_first {
            sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE").bind(requester)
        } else {
            sqlx::query("SELECT 1 FROM requester_addresses WHERE address = $1 FOR UPDATE")
                .bind(&home)
        };
        held.execute(&mut *holding).await.unwrap();
        let sign_in_there = {
            let db = db.clone();
            async move { sign_in(&db, &at_provider).await }
        };
        let remove_it = {
            let (agent, uri) = (agent.clone(), format!("{addresses}/{home}"));
            async move { agent.call("DELETE", &uri, None).await }
        };
        let (signing_in, removing) = if signed_in_first {
            let signing_in = tokio::spawn(sign_in_there);
            assert!(testing::statements_wait_for_locks(&db, 1).await, "{who}");
            (signing_in, tokio::spawn(remove_it))
        } else {
            let removing = tokio::spawn(remove_it);
            assert!(testing::statements_wait_for_locks(&db, 1).await, "{who}");
            (tokio::spawn(sign_in_there), removing)
        };
        assert!(
            testing::statements_wait_for_locks(&db, 2).await,
            "{who}: neither waited for the other"
        );
        holding.commit().await.unwrap();

        let (removed, why) = removing.await.unwrap();
        assert_eq!(removed, StatusCode::NO_CONTENT, "{who}: {why}");
        match signing_in.await.unwrap() {
            Ok(portal) => {
                assert!(linked || signed_in_first, "{who}");
                assert_eq!(session(&portal).await.1, json!(work));
            }
            Err(refusal) => {
                assert!(!linked && !signed_in_first, "{who}: {refusal:?}");
                assert_eq!(refusal, ProviderRefusal::ChangedMeanwhile);
            }
        }
    }
}

/// Ada signed in to the portal of `state` through its identity provider for requesters, whose ID
/// token was `ada-id-token`: her browser.
pub(super) async fn ada_through(state: &AppState) -> Client {
    let issuer = state.portal_identity_provider.as_ref().unwrap().issuer();
    let ada = Identity {
        issuer: issuer.to_owned(),
        id_token: Some(crate::auth::IdToken::new("ada-id-token".to_owned())),
        ..identity("sub-ada", "ada@brightfield.test", true, "Ada")
    };
    let token = crate::portal::sign_in_through_provider(
        &state.db,
        &ada,
        Language::En,
        state.session_limits.now(),
    )
    .await
    .unwrap()
    .unwrap();
    Client::with_cookie(
        state.clone(),
        &format!("{}={token}", crate::portal::SESSION_COOKIE),
    )
}

/// Signs out of the portal: the status and the body.
async fn sign_out(portal: &Client) -> (StatusCode, Value) {
    portal.call("DELETE", "/api/portal/session", None).await
}

/// Signing out of a session opened through the identity provider for requesters sends the browser
/// to end the provider's session too, back to the portal's sign-in page, when the provider offers
/// an end-session endpoint and the session is live; otherwise, and when the provider cannot be
/// reached, only the portal's session ends. A session opened with a link ends only the portal's.
#[sqlx::test]
async fn signing_out_ends_the_provider_s_session_where_it_offers_it(db: PgPool) {
    use crate::http::identity_provider::tests::provider_offering;
    brightfield_with_ada(&db).await;
    let nothing = (StatusCode::OK, json!({"identity_provider_sign_out": null}));
    let offering = with_provider(
        AppState::for_tests(&db),
        &provider_offering(Some("http://127.0.0.1:9/logout?realm=customers")).await,
    );
    let ada = ada_through(&offering).await;
    assert_eq!(
        sign_out(&ada).await,
        (
            StatusCode::OK,
            json!({"identity_provider_sign_out":
                "http://127.0.0.1:9/logout?realm=customers&id_token_hint=ada-id-token\
                 &client_id=brightfield-portal\
                 &post_logout_redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Fportal%2F"})
        )
    );
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    // Signing out twice finds no session, and nothing to end at the provider.
    assert_eq!(sign_out(&ada).await, nothing);

    // A session opened with a link, live, ends only the portal's.
    let by_link = Client::requester(&db, "ada@brightfield.test")
        .await
        .in_state(offering.clone());
    assert_eq!(
        by_link.get("/api/portal/session").await["address"],
        "ada@brightfield.test"
    );
    assert_eq!(sign_out(&by_link).await, nothing);

    // A session that ended on its own ends only the portal's.
    let ada = ada_through(&offering).await;
    offering
        .session_limits
        .clock()
        .advance(std::time::Duration::from_secs(60 * 60));
    assert_eq!(sign_out(&ada).await, nothing);

    let not_offering = with_provider(AppState::for_tests(&db), &provider_offering(None).await);
    let ada = ada_through(&not_offering).await;
    assert_eq!(sign_out(&ada).await, nothing);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );

    let unreachable = with_provider(AppState::for_tests(&db), &unreachable_issuer());
    let ada = ada_through(&unreachable).await;
    assert_eq!(sign_out(&ada).await, nothing);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );

    // The provider gone from the deployment since, its sessions end only the portal's.
    let ada = ada_through(&offering)
        .await
        .in_state(AppState::for_tests(&db));
    assert_eq!(sign_out(&ada).await, nothing);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// The core of `state` with an identity provider for requesters at `issuer`, labelled Brightfield
/// Accounts.
pub(super) fn with_provider(state: AppState, issuer: &str) -> AppState {
    let config = crate::oidc::Config::new(
        crate::oidc::REQUESTERS,
        crate::oidc::Given {
            label: Some("Brightfield Accounts".to_owned()),
            ..crate::oidc::other_side::given(issuer)
        },
        Some("http://127.0.0.1:8080"),
    )
    .unwrap()
    .unwrap();
    AppState {
        portal_identity_provider: Some(crate::oidc::Provider::new(config).unwrap()),
        ..state
    }
}

/// An issuer on this machine where nothing listens any more.
pub(super) fn unreachable_issuer() -> String {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    format!("http://127.0.0.1:{closed}/realms/customers")
}

/// The sign-in page offers the identity provider, by its label, only when one is configured; its
/// places are not found without one.
#[sqlx::test]
async fn the_sign_in_page_offers_the_provider_when_configured(db: PgPool) {
    let without = Client::anonymous(AppState::for_tests(&db));
    assert_eq!(
        without.get("/api/portal/session/options").await,
        json!({"email_link": true, "identity_provider": null})
    );
    for uri in [
        "/api/portal/identity-provider",
        "/api/portal/identity-provider/callback?code=c&state=s",
    ] {
        assert_eq!(
            without.call("GET", uri, None).await.0,
            StatusCode::NOT_FOUND,
            "{uri}"
        );
    }

    let with = Client::anonymous(with_provider(
        AppState::for_tests(&db),
        &unreachable_issuer(),
    ));
    assert_eq!(
        with.get("/api/portal/session/options").await,
        json!({"email_link": true, "identity_provider": {"label": "Brightfield Accounts"}})
    );
}

/// Administration's state of signing in shows how requesters sign in to the portal: whether with
/// an e-mail link, and through which identity provider for requesters, if any.
#[sqlx::test]
async fn administration_shows_how_requesters_sign_in(db: PgPool) {
    let admin = Client::new(&db).await;
    let portal = |state: Value| state["portal"].clone();
    assert_eq!(
        portal(admin.get("/api/admin/identity-provider").await),
        json!({"email_link": true, "identity_provider": null})
    );
    let issuer = "https://login.example.com/realms/customers";
    let admin = admin.in_state(with_provider(AppState::for_tests(&db), issuer));
    let configured = json!({"email_link": true, "identity_provider":
        {"label": "Brightfield Accounts", "issuer": issuer}});
    assert_eq!(
        portal(admin.get("/api/admin/identity-provider").await),
        configured
    );
    crate::email_link::switch_off(&db, true).await.unwrap();
    assert_eq!(
        portal(admin.get("/api/admin/identity-provider").await),
        json!({"email_link": false, "identity_provider":
            {"label": "Brightfield Accounts", "issuer": issuer}})
    );
    // Without the provider any more, requesters sign in with links all the same.
    let admin = admin.in_state(AppState::for_tests(&db));
    assert_eq!(
        portal(admin.get("/api/admin/identity-provider").await),
        json!({"email_link": true, "identity_provider": null})
    );
}

/// A provider that cannot be reached sends the browser back to the portal's sign-in page; what a
/// browser brings back to the callback that the core did not set out with fails the same way.
/// Sign-ins under way are counted apart from the agents': theirs at the limit hold no requester
/// back.
#[sqlx::test]
async fn a_failed_sign_in_comes_back_to_the_portal_s_sign_in_page(db: PgPool) {
    let state = with_provider(AppState::for_tests(&db), &unreachable_issuer());
    sqlx::query(
        "INSERT INTO identity_provider_sign_ins
             (state_hash, nonce, pkce_verifier, side, address, expires_at)
         SELECT sha256(gen_random_uuid()::text::bytea), 'n', 'v', 'agents', '192.0.2.1',
                now() + interval '5 minutes'
         FROM generate_series(1, 20)",
    )
    .execute(&db)
    .await
    .unwrap();
    let browser = Client::with_cookie(state.clone(), "hd_portal_sign_in_state=s");
    for uri in [
        "/api/portal/identity-provider?language=it",
        "/api/portal/identity-provider/callback?code=c&state=s",
        "/api/portal/identity-provider/callback?error=access_denied&state=s",
    ] {
        let (status, headers, _) = browser.call_with_headers("GET", uri, None).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(
            headers[header::LOCATION],
            "/portal/?sign_in_error=failed",
            "{uri}"
        );
        assert!(
            !headers
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|c| c.to_str().unwrap().starts_with("hd_portal_session=")),
            "{uri}"
        );
    }
}

/// The core with the development Keycloak's realm for requesters as its identity provider for
/// requesters, and its realm for agents as the agents'.
fn at_keycloak(db: &PgPool) -> AppState {
    at_keycloak_with_group(db, None)
}

/// As [`at_keycloak`], with `group` as the authorized group for requesters, if any.
fn at_keycloak_with_group(db: &PgPool, group: Option<&str>) -> AppState {
    use crate::oidc::keycloak;
    let given = crate::oidc::Given {
        issuer: Some(keycloak::REQUESTERS_ISSUER.to_owned()),
        client_id: Some("hd-portal".to_owned()),
        client_secret: Some(keycloak::PORTAL_SECRET.to_owned()),
        label: Some("Brightfield Accounts".to_owned()),
        authorized_group: group.map(str::to_owned),
        group_claim: "groups".to_owned(),
    };
    let public_url = Some("http://127.0.0.1:8080");
    let config = crate::oidc::Config::new(crate::oidc::REQUESTERS, given, public_url)
        .unwrap()
        .unwrap();
    let agents = keycloak::settings(keycloak::ISSUER, "hd-core", keycloak::SECRET);
    let agents = crate::oidc::Config::from_settings(agents, public_url)
        .unwrap()
        .unwrap();
    AppState {
        portal_identity_provider: Some(crate::oidc::Provider::new(config).unwrap()),
        identity_provider: Some(crate::oidc::Provider::new(agents).unwrap()),
        ..AppState::for_tests(db)
    }
}

/// The lines an answer set cookies with.
fn set_cookies(headers: &axum::http::HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|line| line.to_str().unwrap().to_owned())
        .collect()
}

/// The cookie `name` an answer set with a value, as `name=value`.
fn cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    set_cookies(headers)
        .into_iter()
        .map(|line| line.split(';').next().unwrap().to_owned())
        .find(|c| c.starts_with(&format!("{name}=")) && c.len() > name.len() + 1)
}

/// Opens the provider's page `to` in a browser of its own, signs in there as `user`, and returns
/// where the provider sends the browser back to.
async fn at_keycloak_as(to: &str, user: &str) -> url::Url {
    at_keycloak_in(&crate::http::identity_provider::tests::browser(), to, user).await
}

/// As [`at_keycloak_as`], in the browser `keycloak`, which keeps its cookies at Keycloak; Keycloak
/// warmed up first, as for the agents' tests, should these come first.
async fn at_keycloak_in(keycloak: &reqwest::Client, to: &str, user: &str) -> url::Url {
    use crate::http::identity_provider::tests::at_keycloak;
    url::Url::parse(&at_keycloak(keycloak, to, user).await).unwrap()
}

/// Sets out from a portal page in `language`, in a browser that has the portal's cookie
/// `portal_cookie`, if any; signs in at Keycloak as `user`; and comes back to the core: where the
/// core sends the browser, and the headers of its answer.
async fn sign_in_through_keycloak(
    state: &AppState,
    user: &str,
    language: &str,
    portal_cookie: Option<&str>,
) -> (String, axum::http::HeaderMap) {
    let keycloak = crate::http::identity_provider::tests::browser();
    sign_in_through_keycloak_in(&keycloak, state, user, language, portal_cookie).await
}

/// As [`sign_in_through_keycloak`], in the browser `keycloak` at Keycloak.
async fn sign_in_through_keycloak_in(
    keycloak: &reqwest::Client,
    state: &AppState,
    user: &str,
    language: &str,
    portal_cookie: Option<&str>,
) -> (String, axum::http::HeaderMap) {
    let page = Client::with_cookie(state.clone(), portal_cookie.unwrap_or_default());
    let (status, begun, body) = page
        .call_with_headers(
            "GET",
            &format!("/api/portal/identity-provider?language={language}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let state_cookie = cookie(&begun, "hd_portal_sign_in_state").expect("the state cookie");
    let language_cookie = cookie(&begun, "hd_portal_sign_in_language").expect("the language");
    let back = at_keycloak_in(keycloak, begun[header::LOCATION].to_str().unwrap(), user).await;
    assert_eq!(
        &back[..url::Position::AfterPath],
        format!(
            "http://127.0.0.1:8080{}",
            crate::oidc::REQUESTERS.callback_path
        )
    );
    let mut cookies = vec![state_cookie, language_cookie];
    cookies.extend(portal_cookie.map(str::to_owned));
    let callback = format!("{}?{}", back.path(), back.query().unwrap_or_default());
    let (status, answer, body) = Client::with_cookie(state.clone(), &cookies.join("; "))
        .call_with_headers("GET", &callback, None)
        .await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let location = answer[header::LOCATION].to_str().unwrap().to_owned();
    (location, answer)
}

/// Ada signs in to the portal through Keycloak from an Italian page, in a browser where Kim was
/// signed in: her session opens, sent to the portal's API only, Kim's ends, and the portal speaks
/// Italian to her. Eli, whose domain Oakmont registered, becomes its requester with Keycloak's
/// name.
#[sqlx::test]
#[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
async fn requesters_sign_in_to_the_portal_through_keycloak(db: PgPool) {
    let (brightfield, _) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let state = at_keycloak(&db);
    let kim_token =
        crate::portal::open_session(&db, kim, "kim@brightfield.test", crate::auth::tests::now())
            .await
            .unwrap();
    let kim_cookie = format!("{}={kim_token}", crate::portal::SESSION_COOKIE);

    let (location, answer) = sign_in_through_keycloak(&state, "ada", "it", Some(&kim_cookie)).await;
    assert_eq!(location, "/portal/");
    let set_session = set_cookies(&answer)
        .into_iter()
        .find(|line| {
            line.starts_with("hd_portal_session=") && !line.starts_with("hd_portal_session=;")
        })
        .expect("a portal session");
    assert!(
        set_session
            .split("; ")
            .any(|part| part == "Path=/api/portal"),
        "{set_session}"
    );
    let ada = Client::with_cookie(state.clone(), set_session.split(';').next().unwrap());
    assert_eq!(
        session(&ada).await,
        (
            json!("Ada Fenwright"),
            json!("ada@brightfield.test"),
            json!("Brightfield"),
            json!("it")
        )
    );
    let kim = Client::with_cookie(state.clone(), &kim_cookie);
    assert_eq!(
        kim.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    // The sign-in's own cookies are removed.
    for name in ["hd_portal_sign_in_state", "hd_portal_sign_in_language"] {
        assert!(
            set_cookies(&answer)
                .iter()
                .any(|line| line.starts_with(&format!("{name}=;"))
                    && line.contains("Path=/api/portal/identity-provider")),
            "{name}: {:?}",
            set_cookies(&answer)
        );
    }

    let (location, answer) = sign_in_through_keycloak(&state, "eli", "en", None).await;
    assert_eq!(location, "/portal/");
    assert!(cookie(&answer, "hd_portal_session").is_some());
    assert_eq!(
        requesters_of(&agent, oakmont).await,
        vec![(json!("Eli Brook"), json!(["eli.brook@oakmont.test"]))]
    );
}

/// Una's address is not verified at Keycloak, and Rafe's is nobody's: both are sent back to the
/// portal's sign-in page with the same answer, without a session; the log says why, without their
/// addresses.
#[sqlx::test]
#[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
async fn keycloak_sign_ins_the_rules_refuse_get_the_same_answer(db: PgPool) {
    let (brightfield, _) = brightfield_with_ada(&db).await;
    testing::requester(&db, brightfield, "una.voss@brightfield.test").await;
    let state = at_keycloak(&db);
    let logs = Logs::default();
    let mut answers = Vec::new();
    {
        let _capture = logs.capture();
        for user in ["una", "rafe"] {
            answers.push(sign_in_through_keycloak(&state, user, "en", None).await);
        }
    }
    for (location, answer) in answers {
        assert_eq!(location, "/portal/?sign_in_error=refused");
        assert_eq!(cookie(&answer, "hd_portal_session"), None);
    }
    let logs = logs.text();
    assert!(logs.contains("reason=\"address_not_verified\""), "{logs}");
    assert!(logs.contains("reason=\"unknown_address\""), "{logs}");
    assert!(logs.contains("side=\"requesters\""), "{logs}");
    for address in ["una.voss@brightfield.test", "rafe.holt@example.com"] {
        assert!(!logs.contains(address), "{logs}");
    }
}

/// A sign-in set out for agents does not come back through the portal's callback, even with its
/// state in the portal's cookie; it still comes back where it set out from.
#[sqlx::test]
#[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
async fn an_agents_sign_in_does_not_come_back_to_the_portal(db: PgPool) {
    crate::agents::add(
        &db,
        &crate::roles::Grant::command_line(),
        "lena.marsh@example.com",
        "Lena",
        None,
        None,
    )
    .await
    .unwrap();
    let state = at_keycloak(&db);
    let (status, begun, body) = Client::anonymous(state.clone())
        .call_with_headers("GET", "/api/session/identity-provider", None)
        .await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let agents_state = cookie(&begun, "hd_sign_in_state").expect("the state cookie");
    let back = at_keycloak_as(begun[header::LOCATION].to_str().unwrap(), "lena").await;
    let query = back.query().unwrap_or_default();

    let state_value = agents_state.trim_start_matches("hd_sign_in_state=");
    let portal = Client::with_cookie(
        state.clone(),
        &format!("hd_portal_sign_in_state={state_value}"),
    );
    let (_, answer, _) = portal
        .call_with_headers(
            "GET",
            &format!("{}?{query}", crate::oidc::REQUESTERS.callback_path),
            None,
        )
        .await;
    assert_eq!(answer[header::LOCATION], "/portal/?sign_in_error=failed");
    assert_eq!(cookie(&answer, "hd_portal_session"), None);

    let agents = Client::with_cookie(state, &agents_state);
    let (_, answer, _) = agents
        .call_with_headers("GET", &format!("{}?{query}", back.path()), None)
        .await;
    assert_eq!(answer[header::LOCATION], "/");
    assert!(cookie(&answer, "hd_session").is_some());
}

/// With the authorized group portal-requesters, Ada, who is in it at Keycloak, signs in; Eli, who
/// is not, is refused with the same answer as any refusal, though Oakmont registered his domain,
/// and is made no requester; the log says why, without his address.
#[sqlx::test]
#[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
async fn keycloak_sign_ins_outside_the_authorized_group_are_refused(db: PgPool) {
    brightfield_with_ada(&db).await;
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let state = at_keycloak_with_group(&db, Some("portal-requesters"));
    let (location, answer) = sign_in_through_keycloak(&state, "ada", "en", None).await;
    assert_eq!(location, "/portal/");
    assert!(cookie(&answer, "hd_portal_session").is_some());

    let logs = Logs::default();
    let (location, answer) = {
        let _capture = logs.capture();
        sign_in_through_keycloak(&state, "eli", "en", None).await
    };
    assert_eq!(location, "/portal/?sign_in_error=refused");
    assert_eq!(cookie(&answer, "hd_portal_session"), None);
    assert_eq!(requesters_of(&agent, oakmont).await, vec![]);
    let logs = logs.text();
    assert!(
        logs.contains("reason=\"not_in_authorized_group\""),
        "{logs}"
    );
    assert!(!logs.contains("eli.brook@oakmont.test"), "{logs}");
}

/// Ada signs in to the portal through Keycloak and signs out: the portal sends her browser to
/// Keycloak with her sign-in's ID token, Keycloak ends its session there and sends her back to the
/// portal's sign-in page, and her next sign-in asks for her password again.
#[sqlx::test]
#[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
async fn requesters_sign_out_of_the_portal_and_of_keycloak(db: PgPool) {
    use crate::oidc::keycloak::REQUESTERS_ISSUER;
    brightfield_with_ada(&db).await;
    let state = at_keycloak(&db);
    let keycloak = crate::http::identity_provider::tests::browser();
    let (_, answer) = sign_in_through_keycloak_in(&keycloak, &state, "ada", "en", None).await;
    let ada = Client::with_cookie(
        state.clone(),
        &cookie(&answer, "hd_portal_session").unwrap(),
    );

    let (status, signed_out) = ada.call("DELETE", "/api/portal/session", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        super::portal_sessions::signed_out()
    );
    let to = url::Url::parse(signed_out["identity_provider_sign_out"].as_str().unwrap()).unwrap();
    assert!(
        to.as_str().starts_with(&format!(
            "{REQUESTERS_ISSUER}/protocol/openid-connect/logout?"
        )),
        "{to}"
    );
    let query: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
    assert_eq!(
        query["post_logout_redirect_uri"],
        "http://127.0.0.1:8080/portal/"
    );
    assert_eq!(query["client_id"], "hd-portal");
    assert!(!query["id_token_hint"].is_empty());
    let back = keycloak.get(to.as_str()).send().await.unwrap();
    assert!(
        back.status().is_redirection(),
        "{}",
        back.text().await.unwrap()
    );
    assert_eq!(
        back.headers()[header::LOCATION],
        "http://127.0.0.1:8080/portal/"
    );

    // Keycloak no longer knows Ada: it asks for her password.
    let (_, again, _) = Client::anonymous(state)
        .call_with_headers("GET", "/api/portal/identity-provider", None)
        .await;
    let page = keycloak
        .get(again[header::LOCATION].to_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.text().await.unwrap().contains("kc-form-login"));
}
