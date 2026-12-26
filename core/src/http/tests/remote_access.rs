//! Remote access through the real router (docs/domain-rules.md, "Add-ons"; ADR 0014), against a
//! stub add-on that offers it in its live details and answers the core's requests for a link.

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{Client, Logs, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing::{self, Answer, Asked, addon_at, fake_addon_routes, serve, supplied_asset};

/// What the stub add-on answers a request for a link.
#[derive(Clone)]
pub(super) enum LinkAnswer {
    /// 200 with a link to `https://mesh.example.com/sharing?c=link-of-<id>` that ends at
    /// `ends_at`, the add-on knowing it as `id`.
    Opened { id: String, ends_at: OffsetDateTime },
    /// 409 with `{"refused": <reason>}`.
    Refused(&'static str),
    /// This status and body.
    Other(StatusCode, Value),
    /// No answer at all.
    Never,
}

/// The requests for a link the stub received: the reference, the headers and the raw body.
type LinkRequests = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

/// A stub add-on on a local port.
pub(super) struct Stub {
    pub(super) url: String,
    /// The references it was asked the live details of.
    reads: Asked,
    links: LinkRequests,
}

/// A stub add-on that answers reads of live details as `details` says for the reference, and
/// requests for a link as `link` says for it.
pub(super) async fn stub(
    details: impl Fn(&str) -> Answer + Clone + Send + Sync + 'static,
    link: impl Fn(&str) -> LinkAnswer + Clone + Send + Sync + 'static,
) -> Stub {
    use axum::response::IntoResponse;
    let (reads, asked) = fake_addon_routes(details);
    let requests = LinkRequests::default();
    let links = axum::Router::new().route(
        "/assets/{reference}/remote-access",
        axum::routing::post({
            let requests = requests.clone();
            move |axum::extract::Path(reference): axum::extract::Path<String>,
                  headers: HeaderMap,
                  body: Bytes| async move {
                requests
                    .lock()
                    .unwrap()
                    .push((reference.clone(), headers, body));
                match link(&reference) {
                    LinkAnswer::Opened { id, ends_at } => axum::Json(json!({
                        "url": format!("https://mesh.example.com/sharing?c=link-of-{id}"),
                        "ends_at": ends_at.format(&Rfc3339).unwrap(),
                        "id": id,
                    }))
                    .into_response(),
                    LinkAnswer::Refused(reason) => {
                        (StatusCode::CONFLICT, axum::Json(json!({"refused": reason})))
                            .into_response()
                    }
                    LinkAnswer::Other(status, body) => (status, axum::Json(body)).into_response(),
                    LinkAnswer::Never => std::future::pending().await,
                }
            }
        }),
    );
    Stub {
        url: serve(reads.merge(links)).await,
        reads: asked,
        links: requests,
    }
}

/// The record as an agent with access to all customers reads it in Administration, filtered by
/// `query`, the most recent first.
async fn record(admin: &Client, query: &str) -> Vec<Value> {
    admin
        .get(&format!("/api/admin/remote-sessions{query}"))
        .await
        .as_array()
        .unwrap()
        .clone()
}

/// The asset's name, the view and why it was refused of each entry, oldest first.
fn outcomes(record: &[Value]) -> Vec<(String, String, Value)> {
    record
        .iter()
        .rev()
        .map(|entry| {
            (
                entry["asset_name"].as_str().unwrap().to_owned(),
                entry["view"].as_str().unwrap().to_owned(),
                entry["refused"].clone(),
            )
        })
        .collect()
}

/// Asks to open `view` of `asset` through `addon`, from the ticket `ticket` if any; the status
/// and the error the agent reads.
async fn open(
    api: &Client,
    asset: uuid::Uuid,
    addon: &str,
    view: &str,
    ticket: Option<i64>,
) -> (StatusCode, Value) {
    let (status, body) = api
        .call(
            "POST",
            &format!("/api/assets/{asset}/remote-sessions"),
            Some(json!({"addon": addon, "view": view, "ticket_number": ticket})),
        )
        .await;
    (status, body["error"].clone())
}

/// Live details that offer `views`, the device reachable now or not.
pub(super) fn offering(views: &[&str], online: bool) -> Value {
    json!({"state": "ok", "remote_access": {"views": views, "online": online}})
}

/// An hour from now, to the second, as a link's end.
fn in_an_hour() -> OffsetDateTime {
    (OffsetDateTime::now_utc() + time::Duration::hours(1))
        .replace_nanosecond(0)
        .unwrap()
}

/// An agent whose role controls assets remotely opens a view of an asset: the core asks the add-on
/// that offers it for a link, signed with the add-on's event secret, with the reference it knows
/// the asset by, the view and the agent's name, and answers the link and its end, which no cache
/// keeps. The record holds the remote session, with the add-on's identifier and the link's end but
/// not the link.
#[sqlx::test]
async fn an_agent_opens_a_view_of_an_asset_through_the_addon_that_offers_it(db: PgPool) {
    let api = Client::new(&db).await;
    let ends_at = in_an_hour();
    let stub = stub(
        |_| Answer::Json(offering(&["desktop", "terminal", "files"], true)),
        move |_| LinkAnswer::Opened {
            id: "share-1".into(),
            ends_at,
        },
    )
    .await;
    let meshcentral = addon_at(&db, "meshcentral", &stub.url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "node//pc 42").await;

    let (status, headers, body) = api
        .call_with_headers(
            "POST",
            &format!("/api/assets/{pc}/remote-sessions"),
            Some(json!({"addon": "meshcentral", "view": "terminal"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        body,
        json!({"url": "https://mesh.example.com/sharing?c=link-of-share-1",
               "ends_at": ends_at.format(&Rfc3339).unwrap()})
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");

    let requests = stub.links.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let (reference, headers, raw) = &requests[0];
    assert_eq!(reference, "node//pc 42", "one path segment, decoded");
    assert_eq!(
        serde_json::from_slice::<Value>(raw).unwrap(),
        json!({"view": "terminal", "agent_name": "marco"})
    );
    let timestamp: u64 = headers[crate::addons::HEADER_TIMESTAMP]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let mut signed = b"POST /assets/node//pc 42/remote-access\n".to_vec();
    signed.extend_from_slice(raw);
    assert_eq!(
        headers[crate::addons::HEADER_SIGNATURE].to_str().unwrap(),
        crate::addons::signature(&meshcentral.event_secret, timestamp, &signed)
    );

    let record = record(&api, "").await;
    assert_eq!(
        record,
        [json!({
            "id": record[0]["id"],
            "agent_id": api.agent,
            "agent_name": "marco",
            "asset_id": pc,
            "asset_name": "PC-0042",
            "customer_id": brightfield,
            "customer_name": "Brightfield",
            "view": "terminal",
            "addon": "meshcentral", "addon_display_name": null,
            "ticket_number": null,
            "started_at": record[0]["started_at"],
            "refused": null,
            "addon_session_id": "share-1",
            "link_ends_at": ends_at.format(&Rfc3339).unwrap(),
            "ended_at": null,
            "ended_by": null,
        })]
    );
}

/// An agent whose role does not control assets remotely is refused, and the attempt recorded,
/// before the add-on is asked anything; so is one without access to the asset's customer, who is
/// answered as for an asset that does not exist, which is not recorded, there being nothing to
/// record it on.
#[sqlx::test]
async fn without_the_permission_or_the_customer_the_attempt_is_refused_and_recorded(db: PgPool) {
    let admin = Client::new(&db).await;
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |_| LinkAnswer::Opened {
            id: "share-1".into(),
            ends_at: in_an_hour(),
        },
    )
    .await;
    addon_at(&db, "meshcentral", &stub.url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "pc-42").await;
    let without = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::WorkTickets, Permission::ManageCatalog],
        &CustomerAccess::All,
    )
    .await;
    let elsewhere = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ControlAssetsRemotely],
        &CustomerAccess::Only(vec![oakmont]),
    )
    .await;

    assert_eq!(
        open(&without, pc, "meshcentral", "desktop", None).await,
        (
            StatusCode::FORBIDDEN,
            json!("Your role does not allow controlling assets remotely.")
        )
    );
    let unknown = open(
        &elsewhere,
        uuid::Uuid::new_v4(),
        "meshcentral",
        "desktop",
        None,
    )
    .await;
    assert_eq!(unknown, (StatusCode::NOT_FOUND, json!("Asset not found.")));
    assert_eq!(
        open(&elsewhere, pc, "meshcentral", "desktop", None).await,
        unknown
    );
    assert!(stub.reads.lock().unwrap().is_empty());
    assert!(stub.links.lock().unwrap().is_empty());

    let record = record(&admin, "").await;
    let refused: Vec<(&str, &str, &str)> = record
        .iter()
        .rev()
        .map(|entry| {
            (
                entry["agent_name"].as_str().unwrap(),
                entry["asset_name"].as_str().unwrap(),
                entry["refused"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        refused,
        [
            ("rita", "PC-0042", "no_permission"),
            ("lena", "PC-0042", "no_customer_access"),
        ]
    );
    // A refused attempt was given no link.
    for entry in &record {
        assert_eq!(
            (&entry["addon_session_id"], &entry["link_ends_at"]),
            (&Value::Null, &Value::Null)
        );
    }
}

/// The core refuses, and records why, an asset that is retired or of an offboarded customer, an
/// add-on switched off or that does not say what it offers in time, a view the add-on does not
/// offer, an add-on that does not reach the asset, a ticket that does not link it and a device the
/// add-on says is offline, all before it asks for a link. A ticket that does not exist and a view
/// the contract does not know are refused unrecorded.
#[sqlx::test]
async fn the_core_refuses_what_cannot_be_opened_and_records_why(db: PgPool) {
    let admin = Client::new(&db).await;
    let stub = stub(
        |reference| match reference {
            "silent" => Answer::Late(
                std::time::Duration::from_secs(3),
                offering(&["desktop"], true),
            ),
            "plain" => Answer::Json(json!({"state": "ok"})),
            "offline" => Answer::Json(offering(&["desktop"], false)),
            _ => Answer::Json(offering(&["desktop", "files"], true)),
        },
        move |_| LinkAnswer::Opened {
            id: "share-1".into(),
            ends_at: in_an_hour(),
        },
    )
    .await;
    let meshcentral = addon_at(&db, "meshcentral", &stub.url).await;
    let meshcentral = Client::new_with_token(&db, &meshcentral.token, admin.agent);
    let (inventory_url, inventory_reads) =
        testing::fake_addon(|_| Answer::Json(offering(&["desktop"], true))).await;
    addon_at(&db, "inventory", &inventory_url).await;
    crate::addons::set_enabled(&db, "inventory", false)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let retired = supplied_asset(&db, brightfield, "PC-0001", "meshcentral", "retired").await;
    let (status, body) = meshcentral
        .call("POST", &format!("/api/addon/assets/{retired}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let gone = supplied_asset(&db, harbor, "PC-0002", "meshcentral", "gone").await;
    crate::customers::offboard(&db, harbor).await.unwrap();
    let off = supplied_asset(&db, brightfield, "PC-0003", "inventory", "off").await;
    let silent = supplied_asset(&db, brightfield, "PC-0004", "meshcentral", "silent").await;
    let plain = supplied_asset(&db, brightfield, "PC-0005", "meshcentral", "plain").await;
    // Named in lower case: a refusal that names it keeps its name as written.
    let offline = supplied_asset(&db, brightfield, "mac-03", "meshcentral", "offline").await;
    let pc = supplied_asset(&db, brightfield, "PC-0007", "meshcentral", "pc-7").await;
    let ticket = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;

    let conflict = |why: &str| (StatusCode::CONFLICT, json!(why));
    let not_linked = format!("Ticket #{ticket} does not refer to the asset PC-0007.");
    for (asset, addon, view, from, answer) in [
        (
            retired,
            "meshcentral",
            "desktop",
            None,
            conflict("The asset PC-0001 is retired."),
        ),
        (
            gone,
            "meshcentral",
            "desktop",
            None,
            conflict("The customer of PC-0002 is offboarded."),
        ),
        (
            off,
            "inventory",
            "desktop",
            None,
            conflict("The add-on inventory is switched off."),
        ),
        (
            silent,
            "meshcentral",
            "desktop",
            None,
            conflict(
                "The add-on meshcentral did not say what it offers on PC-0004: try again in a \
                 moment.",
            ),
        ),
        (
            plain,
            "meshcentral",
            "desktop",
            None,
            conflict("The add-on meshcentral offers no desktop on PC-0005."),
        ),
        (
            pc,
            "meshcentral",
            "terminal",
            None,
            conflict("The add-on meshcentral offers no terminal on PC-0007."),
        ),
        (
            offline,
            "meshcentral",
            "desktop",
            None,
            conflict("The asset mac-03 is offline: try again once it is back."),
        ),
        (
            pc,
            "inventory",
            "desktop",
            None,
            conflict("The asset PC-0007 is not reached through an add-on called inventory."),
        ),
        (
            pc,
            "meshcentral",
            "desktop",
            Some(ticket),
            conflict(&not_linked),
        ),
        // Not recorded: no ticket of that number exists.
        (
            pc,
            "meshcentral",
            "desktop",
            Some(999_999),
            (StatusCode::NOT_FOUND, json!("Ticket not found.")),
        ),
    ] {
        assert_eq!(open(&admin, asset, addon, view, from).await, answer);
    }
    let (status, _) = open(&admin, pc, "meshcentral", "screen", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no such view");
    assert!(
        stub.links.lock().unwrap().is_empty(),
        "no link was asked for"
    );
    assert!(inventory_reads.lock().unwrap().is_empty(), "switched off");

    let refused =
        |asset: &str, view: &str, why: &str| (asset.to_owned(), view.to_owned(), json!(why));
    assert_eq!(
        outcomes(&record(&admin, "").await),
        [
            refused("PC-0001", "desktop", "asset_retired"),
            refused("PC-0002", "desktop", "customer_offboarded"),
            refused("PC-0003", "desktop", "addon_switched_off"),
            refused("PC-0004", "desktop", "addon_unavailable"),
            refused("PC-0005", "desktop", "not_offered"),
            refused("PC-0007", "terminal", "not_offered"),
            refused("mac-03", "desktop", "device_offline"),
            refused("PC-0007", "desktop", "not_offered"),
            refused("PC-0007", "desktop", "not_on_ticket"),
        ]
    );
    let record = record(&admin, &format!("?asset={pc}")).await;
    assert_eq!(
        (&record[1]["addon"], &record[1]["ticket_number"]),
        (&Value::Null, &Value::Null),
        "inventory does not reach PC-0007"
    );
    assert_eq!(
        (&record[0]["addon"], &record[0]["ticket_number"]),
        (&json!("meshcentral"), &json!(ticket))
    );
}

/// The add-on's own refusals are recorded with their reasons, and so is anything else it answers
/// that is not a link: an error, something that is not a link, a link to something else than a
/// web page, an identifier it already gave another session, or a link that ends in the past or
/// later than the longest remote session. Agents read a sentence, never what the add-on sent, and
/// their browser gets no link.
#[sqlx::test]
async fn the_addon_s_refusals_and_failures_are_recorded(db: PgPool) {
    let admin = Client::new(&db).await;
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |reference| match reference {
            "rights" => LinkAnswer::Refused("no_rights"),
            "asleep" => LinkAnswer::Refused("offline"),
            "stale" => LinkAnswer::Refused("not_offered"),
            "puzzled" => LinkAnswer::Refused("maintenance"),
            "failing" => LinkAnswer::Other(StatusCode::INTERNAL_SERVER_ERROR, json!({})),
            "garbage" => LinkAnswer::Other(StatusCode::OK, json!({"link": "somewhere"})),
            "script" => LinkAnswer::Other(
                StatusCode::OK,
                json!({"url": "javascript:alert('link-of-script')",
                       "ends_at": in_an_hour().format(&Rfc3339).unwrap(), "id": "share-9"}),
            ),
            "ended" => LinkAnswer::Opened {
                id: "share-10".into(),
                ends_at: in_an_hour() - time::Duration::hours(2),
            },
            "endless" => LinkAnswer::Opened {
                id: "share-11".into(),
                ends_at: in_an_hour() + time::Duration::hours(8),
            },
            _ => LinkAnswer::Opened {
                id: "share-1".into(),
                ends_at: in_an_hour(),
            },
        },
    )
    .await;
    addon_at(&db, "meshcentral", &stub.url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let failed = |asset: &str| {
        format!(
            "The add-on meshcentral could not open remote access to {asset}: the core's log says \
         why."
        )
    };
    let mut cases = Vec::new();
    for (name, reference, answer) in [
        (
            "PC-0001",
            "rights",
            "The add-on meshcentral has no rights to open remote access to PC-0001 in its system: \
             those who manage it there can give them."
                .to_owned(),
        ),
        (
            "PC-0002",
            "asleep",
            "The asset PC-0002 is offline: try again once it is back.".to_owned(),
        ),
        (
            "PC-0003",
            "stale",
            "The add-on meshcentral offers no desktop on PC-0003.".to_owned(),
        ),
        ("PC-0004", "puzzled", failed("PC-0004")),
        ("PC-0005", "failing", failed("PC-0005")),
        ("PC-0006", "garbage", failed("PC-0006")),
        ("PC-0007", "script", failed("PC-0007")),
        ("PC-0008", "first", String::new()),
        ("PC-0009", "again", failed("PC-0009")),
        ("PC-0010", "ended", failed("PC-0010")),
        ("PC-0011", "endless", failed("PC-0011")),
    ] {
        let asset = supplied_asset(&db, brightfield, name, "meshcentral", reference).await;
        cases.push((asset, answer));
    }
    for (asset, answer) in cases {
        let (status, error) = open(&admin, asset, "meshcentral", "desktop", None).await;
        if answer.is_empty() {
            assert_eq!(status, StatusCode::CREATED, "{error}");
        } else {
            assert_eq!((status, error), (StatusCode::CONFLICT, json!(answer)));
        }
    }

    let record = record(&admin, "").await;
    let refused: Vec<(&str, &Value)> = record
        .iter()
        .rev()
        .map(|entry| (entry["asset_name"].as_str().unwrap(), &entry["refused"]))
        .collect();
    assert_eq!(
        refused,
        [
            ("PC-0001", &json!("addon_no_rights")),
            ("PC-0002", &json!("device_offline")),
            ("PC-0003", &json!("not_offered")),
            ("PC-0004", &json!("addon_error")),
            ("PC-0005", &json!("addon_error")),
            ("PC-0006", &json!("addon_error")),
            ("PC-0007", &json!("addon_error")),
            ("PC-0008", &Value::Null),
            // The add-on gave share-1 to PC-0008's session already.
            ("PC-0009", &json!("addon_error")),
            ("PC-0010", &json!("addon_error")),
            ("PC-0011", &json!("addon_error")),
        ]
    );
    assert!(
        !Value::Array(record).to_string().contains("link-of-"),
        "the record holds no link"
    );
}

/// A link the add-on made but the core refuses keeps the add-on's identifier on the refused
/// attempt, so that an administrator matches it to the share in the add-on's system: a link whose
/// end is past or more than 485 minutes away, one that is no web page, and one longer than 2000
/// characters as the agent's browser would get it. An identifier the add-on gave another session
/// or attempt already is not kept twice, and the log says so, never quoting the link. Such an
/// attempt is no remote session: it is not in the ticket's history, and the add-on saying that it
/// ended finds no session and changes nothing.
#[sqlx::test]
async fn a_link_the_core_refuses_keeps_the_addon_s_identifier_but_is_no_session(db: PgPool) {
    let admin = Client::new(&db).await;
    let ends_at = in_an_hour();
    let link_of = |length: usize| {
        let start = "https://mesh.example.com/sharing?c=link-of-";
        format!("{start}{}", "x".repeat(length - start.len()))
    };
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |reference| {
            let answer = |url: String| {
                LinkAnswer::Other(
                    StatusCode::OK,
                    json!({"url": url, "ends_at": ends_at.format(&Rfc3339).unwrap(),
                           "id": format!("share-{reference}")}),
                )
            };
            match reference {
                "first" | "again" => LinkAnswer::Opened {
                    id: "share-1".into(),
                    ends_at,
                },
                "again-ended" => LinkAnswer::Opened {
                    id: "share-1".into(),
                    ends_at: ends_at - time::Duration::hours(2),
                },
                "ended" => LinkAnswer::Opened {
                    id: "share-ended".into(),
                    ends_at: ends_at - time::Duration::hours(2),
                },
                "endless" => LinkAnswer::Opened {
                    id: "share-endless".into(),
                    ends_at: ends_at + time::Duration::hours(8),
                },
                "script" => answer("javascript:alert('link-of-script')".into()),
                "long" => answer(link_of(2001)),
                "limit" => answer(link_of(2000)),
                // Under 2000 characters as written, over once its spaces are percent-encoded.
                _ => answer(format!(
                    "https://mesh.example.com/sharing?c=link-of-spaced{}",
                    " x".repeat(700)
                )),
            }
        },
    )
    .await;
    let scope = [crate::addons::REMOTE_SESSIONS_WRITE.to_owned()];
    let meshcentral = crate::addons::register(&db, "meshcentral", &stub.url, &[], &scope)
        .await
        .unwrap();
    let meshcentral = Client::new_with_token(&db, &meshcentral.token, admin.agent);
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;
    let logs = Logs::default();
    let capturing = logs.capture();
    for (name, reference) in [
        ("PC-0001", "first"),
        ("PC-0002", "again"),
        ("PC-0003", "ended"),
        ("PC-0004", "endless"),
        ("PC-0005", "again-ended"),
        ("PC-0006", "script"),
        ("PC-0007", "long"),
        ("PC-0008", "spaced"),
        ("PC-0009", "limit"),
    ] {
        let asset = supplied_asset(&db, brightfield, name, "meshcentral", reference).await;
        let (status, body) = admin
            .call(
                "PUT",
                &format!("/api/tickets/{number}/assets/{asset}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        let (status, error) = open(&admin, asset, "meshcentral", "desktop", Some(number)).await;
        if matches!(reference, "first" | "limit") {
            assert_eq!(status, StatusCode::CREATED, "{name}: {error}");
        } else {
            let failed = format!(
                "The add-on meshcentral could not open remote access to {name}: the core's log \
                 says why."
            );
            assert_eq!((status, error), (StatusCode::CONFLICT, json!(failed)));
        }
    }
    drop(capturing);

    let before = record(&admin, "").await;
    let outcomes: Vec<(&str, &Value, &Value, bool)> = before
        .iter()
        .rev()
        .map(|entry| {
            (
                entry["asset_name"].as_str().unwrap(),
                &entry["refused"],
                &entry["addon_session_id"],
                entry["link_ends_at"].is_string(),
            )
        })
        .collect();
    let failed = json!("addon_error");
    assert_eq!(
        outcomes,
        [
            ("PC-0001", &Value::Null, &json!("share-1"), true),
            // The add-on gave share-1 to PC-0001's session already.
            ("PC-0002", &failed, &Value::Null, false),
            ("PC-0003", &failed, &json!("share-ended"), false),
            ("PC-0004", &failed, &json!("share-endless"), false),
            ("PC-0005", &failed, &Value::Null, false),
            ("PC-0006", &failed, &json!("share-script"), false),
            ("PC-0007", &failed, &json!("share-long"), false),
            ("PC-0008", &failed, &json!("share-spaced"), false),
            ("PC-0009", &Value::Null, &json!("share-limit"), true),
        ]
    );
    assert!(before.iter().all(|entry| entry["ended_at"].is_null()));
    let logs = logs.text();
    assert!(
        logs.lines()
            .any(|line| line.contains("given before") && line.contains("share-1")),
        "{logs}"
    );
    assert!(!logs.contains("link-of-"), "the log quotes no link: {logs}");

    let ticket = admin.get(&format!("/api/tickets/{number}")).await;
    let history: Vec<&str> = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "remote_session")
        .map(|entry| entry["asset_name"].as_str().unwrap())
        .collect();
    assert_eq!(history, ["PC-0001", "PC-0009"], "{ticket}");

    for id in ["share-ended", "share-endless", "share-script", "share-long"] {
        let (status, body) = meshcentral
            .call(
                "POST",
                "/api/addon/remote-sessions/end",
                Some(json!({"id": id})),
            )
            .await;
        assert_eq!(
            (status, &body["error"]),
            (StatusCode::NOT_FOUND, &json!("Remote session not found.")),
            "{id}"
        );
    }
    assert_eq!(record(&admin, "").await, before, "nothing ended");
}

/// Administration lists the record, the most recent first, narrowed to an agent, a customer, an
/// asset and a period, alone or together.
#[sqlx::test]
async fn administration_lists_the_record_by_agent_customer_asset_and_period(db: PgPool) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let admin = Client::new(&db).await;
    let shares = Arc::new(AtomicUsize::new(0));
    let stub = stub(
        |_| Answer::Json(offering(&["desktop", "terminal", "files"], true)),
        move |_| LinkAnswer::Opened {
            id: format!("share-{}", shares.fetch_add(1, Ordering::SeqCst)),
            ends_at: in_an_hour(),
        },
    )
    .await;
    addon_at(&db, "meshcentral", &stub.url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let pc = supplied_asset(&db, brightfield, "PC-0001", "meshcentral", "pc-1").await;
    let laptop = supplied_asset(&db, brightfield, "PC-0002", "meshcentral", "pc-2").await;
    let srv = supplied_asset(&db, oakmont, "SRV-01", "meshcentral", "srv-1").await;
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ControlAssetsRemotely],
        &CustomerAccess::All,
    )
    .await;
    for (api, asset, view) in [
        (&admin, pc, "desktop"),
        (&ines, srv, "terminal"),
        (&ines, pc, "files"),
        (&admin, laptop, "desktop"),
    ] {
        let (status, error) = open(api, asset, "meshcentral", view, None).await;
        assert_eq!(status, StatusCode::CREATED, "{error}");
    }
    let opened = |asset: &str, view: &str| (asset.to_owned(), view.to_owned(), Value::Null);

    let everything = record(&admin, "").await;
    assert_eq!(
        outcomes(&everything),
        [
            opened("PC-0001", "desktop"),
            opened("SRV-01", "terminal"),
            opened("PC-0001", "files"),
            opened("PC-0002", "desktop"),
        ]
    );
    assert_eq!(
        outcomes(&record(&admin, &format!("?agent={}", ines.agent)).await),
        [opened("SRV-01", "terminal"), opened("PC-0001", "files")]
    );
    assert_eq!(
        outcomes(&record(&admin, &format!("?customer={oakmont}")).await),
        [opened("SRV-01", "terminal")]
    );
    assert_eq!(
        outcomes(&record(&admin, &format!("?asset={pc}")).await),
        [opened("PC-0001", "desktop"), opened("PC-0001", "files")]
    );
    assert_eq!(
        outcomes(
            &record(
                &admin,
                &format!("?customer={brightfield}&agent={}", admin.agent)
            )
            .await
        ),
        [opened("PC-0001", "desktop"), opened("PC-0002", "desktop")]
    );
    // From the third one started on, and before it: the time as the record gives it.
    let third = everything[1]["started_at"].as_str().unwrap();
    let encoded = third.replace(':', "%3A").replace('+', "%2B");
    assert_eq!(
        outcomes(&record(&admin, &format!("?from={encoded}")).await),
        [opened("PC-0001", "files"), opened("PC-0002", "desktop")]
    );
    assert_eq!(
        outcomes(&record(&admin, &format!("?to={encoded}&asset={pc}")).await),
        [opened("PC-0001", "desktop")]
    );
}

/// The add-on says that a remote session ended, by its identifier for it, with the scope
/// `remote_sessions:write`: the record ends it then, once. Saying so again, or after the link's
/// end, changes nothing; an identifier the add-on never gave, another add-on's included, is not
/// found. A session the add-on never says ended has ended at the link's end, once that is past:
/// the test moves the core's clock past it.
#[sqlx::test]
async fn a_remote_session_ends_by_the_addon_s_call_or_at_the_link_s_end(db: PgPool) {
    let admin = Client::new(&db).await;
    let in_half_an_hour = in_an_hour() - time::Duration::minutes(30);
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |reference| LinkAnswer::Opened {
            id: format!("share-{reference}"),
            ends_at: match reference {
                "past" => in_half_an_hour,
                "on" => in_an_hour() + time::Duration::hours(2),
                _ => in_an_hour(),
            },
        },
    )
    .await;
    let scope = [crate::addons::REMOTE_SESSIONS_WRITE.to_owned()];
    let meshcentral = crate::addons::register(&db, "meshcentral", &stub.url, &[], &scope)
        .await
        .unwrap();
    // The add-on's calls reach the same core, whose clock the test moves.
    let meshcentral =
        Client::new_with_token(&db, &meshcentral.token, admin.agent).in_state(admin.state.clone());
    let other = crate::addons::register(&db, "inventory", "http://127.0.0.1:9", &[], &scope)
        .await
        .unwrap();
    let other = Client::new_with_token(&db, &other.token, admin.agent);
    let unscoped = super::addon(&db, &admin, "printers", &[]).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    for (name, reference) in [("PC-0001", "ended"), ("PC-0002", "past"), ("PC-0003", "on")] {
        let asset = supplied_asset(&db, brightfield, name, "meshcentral", reference).await;
        let (status, error) = open(&admin, asset, "meshcentral", "desktop", None).await;
        assert_eq!(status, StatusCode::CREATED, "{error}");
    }
    let end = async |addon: &Client, id: &str| {
        addon
            .call(
                "POST",
                "/api/addon/remote-sessions/end",
                Some(json!({"id": id})),
            )
            .await
    };

    assert_eq!(
        end(&meshcentral, " share-ended ").await.0,
        StatusCode::NO_CONTENT
    );
    let ended = record(&admin, "").await;
    assert_eq!(
        end(&meshcentral, "share-ended").await.0,
        StatusCode::NO_CONTENT
    );
    for (addon, id) in [(&meshcentral, "share-unknown"), (&other, "share-on")] {
        let (status, body) = end(addon, id).await;
        assert_eq!(
            (status, &body["error"]),
            (StatusCode::NOT_FOUND, &json!("Remote session not found.")),
            "{id}"
        );
    }
    let (status, body) = end(&unscoped, "share-on").await;
    assert_eq!(
        (status, &body["error"]),
        (
            StatusCode::CONFLICT,
            &json!("The add-on printers lacks the scope remote_sessions:write.")
        )
    );

    assert_eq!(
        record(&admin, "").await,
        ended,
        "nothing changed after the first end"
    );

    // An hour later, share-past's link has ended, and with it the session; saying so then
    // changes nothing.
    admin
        .state
        .clock
        .advance(std::time::Duration::from_secs(3600));
    assert_eq!(
        end(&meshcentral, "share-past").await.0,
        StatusCode::NO_CONTENT
    );
    let record = record(&admin, "").await;
    let ends: Vec<(&str, &Value, &Value)> = record
        .iter()
        .rev()
        .map(|entry| {
            (
                entry["addon_session_id"].as_str().unwrap(),
                &entry["ended_by"],
                &entry["ended_at"],
            )
        })
        .collect();
    let past = json!(in_half_an_hour.format(&Rfc3339).unwrap());
    assert_eq!(
        ends,
        [
            ("share-ended", &json!("addon"), &ended[2]["ended_at"]),
            ("share-past", &json!("link_end"), &past),
            ("share-on", &Value::Null, &Value::Null),
        ]
    );
    let parse = |at: &Value| OffsetDateTime::parse(at.as_str().unwrap(), &Rfc3339).unwrap();
    let first = &record[2];
    assert!(parse(&first["started_at"]) <= parse(&first["ended_at"]));
    assert!(parse(&first["ended_at"]) < parse(&first["link_ends_at"]));
}

/// Nobody changes or deletes the record: the API reads it, in Administration and for an asset,
/// records an opening and lets the add-on say a session ended, and has nothing else for it.
#[test]
fn the_api_neither_changes_nor_deletes_the_record() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let mut operations = Vec::new();
    for (path, methods) in spec["paths"].as_object().unwrap() {
        if path.contains("remote-session") {
            for method in methods.as_object().unwrap().keys() {
                operations.push(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    operations.sort();
    assert_eq!(
        operations,
        [
            "GET /api/admin/remote-sessions",
            "GET /api/assets/{id}/remote-sessions",
            "POST /api/addon/remote-sessions/end",
            "POST /api/assets/{id}/remote-sessions",
        ]
    );
}

/// A remote session opened from a ticket, of one of its assets, shows in the ticket's history
/// with the agent, the asset, the view, its start and, once it ended, its end; refused attempts
/// and sessions opened elsewhere do not, nor does any link. Add-ons reading the ticket see none.
#[sqlx::test]
async fn a_remote_session_opened_from_a_ticket_shows_in_its_history(db: PgPool) {
    let admin = Client::new(&db).await;
    let ends_at = in_an_hour();
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |reference| LinkAnswer::Opened {
            id: format!("share-{reference}"),
            ends_at,
        },
    )
    .await;
    let scope = [
        crate::addons::REMOTE_SESSIONS_WRITE.to_owned(),
        crate::addons::TICKETS_READ.to_owned(),
    ];
    let meshcentral = crate::addons::register(&db, "meshcentral", &stub.url, &[], &scope)
        .await
        .unwrap();
    let meshcentral = Client::new_with_token(&db, &meshcentral.token, admin.agent);
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "pc").await;
    let other = supplied_asset(&db, brightfield, "PC-0043", "meshcentral", "other").await;
    let number = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;
    let (status, body) = admin
        .call("PUT", &format!("/api/tickets/{number}/assets/{pc}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, error) = open(&admin, pc, "meshcentral", "desktop", Some(number)).await;
    assert_eq!(status, StatusCode::CREATED, "{error}");
    let (status, _) = open(&admin, pc, "meshcentral", "terminal", Some(number)).await;
    assert_eq!(status, StatusCode::CONFLICT, "not offered: refused");
    let (status, error) = open(&admin, other, "meshcentral", "desktop", None).await;
    assert_eq!(status, StatusCode::CREATED, "{error}");

    let sessions = |ticket: &Value| -> Vec<Value> {
        ticket["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["kind"] == "remote_session")
            .cloned()
            .collect()
    };
    let ticket = admin.get(&format!("/api/tickets/{number}")).await;
    let history = sessions(&ticket);
    assert_eq!(
        history,
        [json!({
            "kind": "remote_session",
            "id": history[0]["id"],
            "agent_name": "marco",
            "asset_id": pc,
            "asset_name": "PC-0042",
            "view": "desktop",
            "addon": "meshcentral", "addon_display_name": null,
            "started_at": history[0]["started_at"],
            "link_ends_at": ends_at.format(&Rfc3339).unwrap(),
            "ended_at": null,
            "ended_by": null,
        })]
    );
    assert!(!ticket.to_string().contains("link-of-"));
    assert_eq!(
        record(&admin, &format!("?asset={pc}")).await[1]["ticket_number"],
        json!(number)
    );

    let (status, _) = meshcentral
        .call(
            "POST",
            "/api/addon/remote-sessions/end",
            Some(json!({"id": "share-pc"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let history = sessions(&admin.get(&format!("/api/tickets/{number}")).await);
    assert_eq!(history[0]["ended_by"], "addon");
    assert!(history[0]["ended_at"].is_string());

    let read_by_addon = meshcentral
        .get(&format!("/api/addon/tickets/{number}"))
        .await;
    assert!(sessions(&read_by_addon).is_empty(), "{read_by_addon}");
}

/// An add-on built on the Rust SDK offers remote access in its live details, answers the core's
/// requests for a link and says that a remote session ended: the SDK's router checks the core's
/// signature with the event secret and hands its handler the reference as the add-on gave it, the
/// view and the agent's name; the core opens the link it answers, records its refusal, and does
/// not ask about a device it says is offline; and the SDK's client ends the session in the record.
#[sqlx::test]
async fn an_addon_built_on_the_sdk_opens_and_ends_remote_sessions(db: PgPool) {
    use hd_addon_sdk::live_details::{DetailState, LiveDetails};
    use hd_addon_sdk::remote_access::{
        LinkAnswer, LinkRequest, Offering, Refusal, RemoteAccess, RemoteLink, View,
    };
    let api = Client::new(&db).await;
    let ends_at = in_an_hour();
    let scope = [crate::addons::REMOTE_SESSIONS_WRITE.to_owned()];
    let meshcentral =
        crate::addons::register(&db, "meshcentral", "http://127.0.0.1:9", &[], &scope)
            .await
            .unwrap();
    let asked: Arc<Mutex<Vec<(String, LinkRequest)>>> = Arc::default();
    let addon = hd_addon_sdk::server::remote_access_router(
        hd_addon_sdk::Verifier::new(meshcentral.event_secret.clone()),
        |reference: String| async move {
            Ok(Some(Offering {
                details: LiveDetails {
                    state: DetailState::Ok,
                    fields: vec![],
                    links: vec![],
                },
                remote_access: Some(RemoteAccess {
                    views: vec![View::Desktop, View::Terminal],
                    online: reference != "node//pc 43",
                }),
            }))
        },
        {
            let asked = asked.clone();
            move |reference: String, request: LinkRequest| {
                let view = request.view;
                asked.lock().unwrap().push((reference, request));
                async move {
                    Ok(match view {
                        View::Desktop => LinkAnswer::Link(RemoteLink::new(
                            "https://mesh.example.com/sharing?c=a1b2",
                            ends_at,
                            "share-a1b2c3",
                        )),
                        _ => LinkAnswer::Refused(Refusal::NoRights),
                    })
                }
            }
        },
    );
    sqlx::query("UPDATE addons SET url = $1")
        .bind(serve(addon).await)
        .execute(&db)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "node//pc 42").await;
    let away = supplied_asset(&db, brightfield, "PC-0043", "meshcentral", "node//pc 43").await;

    let (status, link) = api
        .call(
            "POST",
            &format!("/api/assets/{pc}/remote-sessions"),
            Some(json!({"addon": "meshcentral", "view": "desktop"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{link}");
    assert_eq!(
        link,
        json!({"url": "https://mesh.example.com/sharing?c=a1b2",
               "ends_at": ends_at.format(&Rfc3339).unwrap()})
    );
    let (status, error) = open(&api, pc, "meshcentral", "terminal", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        error,
        json!(
            "The add-on meshcentral has no rights to open remote access to PC-0042 in its system: \
             those who manage it there can give them."
        )
    );
    let (status, _) = open(&api, away, "meshcentral", "desktop", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let asked = asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [
            (
                "node//pc 42".to_owned(),
                LinkRequest {
                    view: View::Desktop,
                    agent_name: "marco".into()
                }
            ),
            (
                "node//pc 42".to_owned(),
                LinkRequest {
                    view: View::Terminal,
                    agent_name: "marco".into()
                }
            ),
        ],
        "the offline device is not asked about"
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::http::router(crate::http::AppState::for_tests(&db));
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });
    let sdk = hd_addon_sdk::Client::new(&core, &meshcentral.token).unwrap();
    sdk.end_remote_session("share-a1b2c3").await.unwrap();
    let unknown = sdk.end_remote_session("share-zzz").await.unwrap_err();
    assert_eq!(unknown.status(), Some(404));

    let record = record(&api, "").await;
    assert_eq!(
        outcomes(&record),
        [
            ("PC-0042".to_owned(), "desktop".to_owned(), Value::Null),
            (
                "PC-0042".to_owned(),
                "terminal".to_owned(),
                json!("addon_no_rights")
            ),
            (
                "PC-0043".to_owned(),
                "desktop".to_owned(),
                json!("device_offline")
            ),
        ]
    );
    let opened = &record[2];
    assert_eq!(
        (&opened["addon_session_id"], &opened["ended_by"]),
        (&json!("share-a1b2c3"), &json!("addon"))
    );
}

/// The specification describes the request for a link the core makes of an add-on, as a webhook
/// beside the events and the read of live details: `POST <url>/assets/{reference}/remote-access`,
/// signed, with the view and the agent's name, answered with the link, its end and the add-on's
/// identifier, or refused with a reason.
#[test]
fn the_specification_describes_the_request_for_a_link() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let operation = &spec["webhooks"]["remote_access"]["post"];
    let parameters: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["reference", "hd-timestamp", "hd-signature"]);
    let fields = |schema: &Value| -> Vec<String> {
        let name = schema["$ref"].as_str().unwrap().rsplit('/').next().unwrap();
        let mut fields: Vec<String> = spec["components"]["schemas"][name]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        fields.sort();
        fields
    };
    let json = "/content/application~1json/schema";
    assert_eq!(
        fields(operation.pointer(&format!("/requestBody{json}")).unwrap()),
        ["agent_name", "view"]
    );
    assert_eq!(
        fields(operation.pointer(&format!("/responses/200{json}")).unwrap()),
        ["ends_at", "id", "url"]
    );
    assert_eq!(
        fields(operation.pointer(&format!("/responses/409{json}")).unwrap()),
        ["refused"]
    );
}

/// The page of `asset`'s remote sessions and refused attempts that `api` reads, the one after the
/// entry `before` when given: the status and the answer.
async fn of_asset(api: &Client, asset: uuid::Uuid, before: Option<&Value>) -> (StatusCode, Value) {
    let query = before
        .map(|id| format!("?before={}", id.as_str().unwrap()))
        .unwrap_or_default();
    api.call(
        "GET",
        &format!("/api/assets/{asset}/remote-sessions{query}"),
        None,
    )
    .await
}

/// An asset's page reads its own remote sessions and refused attempts, the most recent first, with
/// the agent, the view, the add-on, the ticket it was opened from, its start and end or why it was
/// refused, and neither the link nor the add-on's identifier for it; another asset's are not
/// there. Every agent with access to the asset's customer reads them, whatever the role allows;
/// for an agent without it the asset is not found, as one that does not exist.
#[sqlx::test]
async fn an_asset_s_page_reads_its_remote_sessions_and_refused_attempts(db: PgPool) {
    let admin = Client::new(&db).await;
    let ends_at = in_an_hour();
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |reference| LinkAnswer::Opened {
            id: format!("share-{reference}"),
            ends_at,
        },
    )
    .await;
    addon_at(&db, "meshcentral", &stub.url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "pc").await;
    let other = supplied_asset(&db, brightfield, "PC-0043", "meshcentral", "other").await;
    let number = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;
    let (status, body) = admin
        .call("PUT", &format!("/api/tickets/{number}/assets/{pc}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let rita = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let (status, error) = open(&admin, pc, "meshcentral", "desktop", Some(number)).await;
    assert_eq!(status, StatusCode::CREATED, "{error}");
    let (status, error) = open(&admin, other, "meshcentral", "desktop", None).await;
    assert_eq!(status, StatusCode::CREATED, "{error}");
    let (status, _) = open(&admin, pc, "meshcentral", "terminal", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "not offered: refused");
    let (status, _) = open(&rita, pc, "meshcentral", "files", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no permission: refused");

    let (status, page) = of_asset(&admin, pc, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let entries = page["remote_sessions"].as_array().unwrap();
    let ends_at = ends_at.format(&Rfc3339).unwrap();
    assert_eq!(
        page,
        json!({
            "remote_sessions": [
                {
                    "id": entries[0]["id"], "agent_name": "rita", "view": "files",
                    "addon": "meshcentral", "addon_display_name": null, "ticket_number": null,
                    "started_at": entries[0]["started_at"], "refused": "no_permission",
                    "link_ends_at": null, "ended_at": null, "ended_by": null,
                },
                {
                    "id": entries[1]["id"], "agent_name": "marco", "view": "terminal",
                    "addon": "meshcentral", "addon_display_name": null, "ticket_number": null,
                    "started_at": entries[1]["started_at"], "refused": "not_offered",
                    "link_ends_at": null, "ended_at": null, "ended_by": null,
                },
                {
                    "id": entries[2]["id"], "agent_name": "marco", "view": "desktop",
                    "addon": "meshcentral", "addon_display_name": null, "ticket_number": number,
                    "started_at": entries[2]["started_at"], "refused": null,
                    "link_ends_at": ends_at, "ended_at": null, "ended_by": null,
                },
            ],
            "next": null,
        })
    );
    assert!(!page.to_string().contains("share-"), "{page}");
    // Whatever the role allows, within the access to the asset's customer.
    assert_eq!(of_asset(&rita, pc, None).await, (StatusCode::OK, page));

    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ControlAssetsRemotely],
        &CustomerAccess::Only(vec![oakmont]),
    )
    .await;
    let unknown = of_asset(&admin, uuid::Uuid::new_v4(), None).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND, "{}", unknown.1);
    assert_eq!(of_asset(&lena, pc, None).await, unknown);
}

/// An asset's remote sessions come 20 at a time, the most recent first, and `next` reads the 20
/// before: attempts that started at the same time, as the core's clock gives them here, are told
/// apart, so that the pages neither repeat nor skip one, also when one is recorded between them.
#[sqlx::test]
async fn an_asset_s_remote_sessions_come_twenty_at_a_time(db: PgPool) {
    let admin = Client::new(&db).await;
    let state = crate::http::AppState {
        clock: crate::clock::Clock::test(),
        ..admin.state.clone()
    };
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = testing::asset(&db, brightfield, "Desktop", "PC-0042").await;
    let other = testing::asset(&db, brightfield, "Desktop", "PC-0043").await;
    // Refused at once, the role not controlling assets remotely, so that no add-on is needed.
    let rita = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await
    .in_state(state.clone());
    let attempt = async |asset| {
        let (status, _) = open(&rita, asset, "meshcentral", "desktop", None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    };
    let first = state.clock.now().format(&Rfc3339).unwrap();
    for _ in 0..6 {
        attempt(pc).await;
    }
    state.clock.advance(std::time::Duration::from_secs(1));
    let second = state.clock.now().format(&Rfc3339).unwrap();
    for _ in 0..19 {
        attempt(pc).await;
    }
    attempt(other).await;
    let started = |page: &Value| -> Vec<String> {
        page["remote_sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["started_at"].as_str().unwrap().to_owned())
            .collect()
    };
    let ids = |page: &Value| -> Vec<Value> {
        page["remote_sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].clone())
            .collect()
    };

    let (status, newest) = of_asset(&admin, pc, None).await;
    assert_eq!(status, StatusCode::OK, "{newest}");
    let mut expected = vec![second.clone(); 19];
    expected.push(first.clone());
    assert_eq!(started(&newest), expected);
    assert!(newest["next"].is_string(), "{newest}");
    assert_eq!(of_asset(&admin, pc, None).await.1, newest, "the same again");

    let (status, older) = of_asset(&admin, pc, Some(&newest["next"])).await;
    assert_eq!(status, StatusCode::OK, "{older}");
    assert_eq!(started(&older), vec![first.clone(); 5]);
    assert_eq!(older["next"], Value::Null);
    let mut every: Vec<Value> = ids(&newest).into_iter().chain(ids(&older)).collect();
    every.sort_by_key(|id| id.to_string());
    every.dedup();
    assert_eq!(every.len(), 25, "none twice, none of the other asset");

    // One more recorded meanwhile shows first, and leaves the page after the one read before.
    state.clock.advance(std::time::Duration::from_secs(1));
    attempt(pc).await;
    assert_eq!(
        of_asset(&admin, pc, Some(&newest["next"])).await,
        (StatusCode::OK, older)
    );
    let (_, now_newest) = of_asset(&admin, pc, None).await;
    assert_eq!(ids(&now_newest)[1..], ids(&newest)[..19]);

    let beyond_time = format!("{}_{pc}", i128::MAX / 10);
    let before_postgres = format!("-220000000000000000_{pc}");
    for before in ["yesterday", &beyond_time, &before_postgres] {
        let (status, body) = of_asset(&admin, pc, Some(&json!(before))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{before}: {body}");
    }
}

/// The ticket an attempt was made from shows on the asset's page only to agents with access to
/// that ticket's customer: an agent limited to the asset's customer, who may have named another
/// customer's ticket, or whose ticket moved since to another customer, does not see its number.
#[sqlx::test]
async fn an_asset_s_remote_sessions_show_only_tickets_within_the_access(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let pc = testing::asset(&db, brightfield, "Desktop", "PC-0042").await;
    let theirs = testing::ticket(&db, oakmont, None, "<srv@oakmont.test>").await;
    let moving = testing::ticket(&db, brightfield, None, "<printer@brightfield.test>").await;
    let ours = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ControlAssetsRemotely],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    // Refused before any add-on is asked: Oakmont's ticket is outside Lena's access, and the
    // others do not link the asset.
    let (status, _) = open(&lena, pc, "meshcentral", "desktop", Some(theirs)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for number in [moving, ours] {
        let (status, _) = open(&lena, pc, "meshcentral", "desktop", Some(number)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let (status, body) = admin
        .call(
            "PUT",
            &format!("/api/tickets/{moving}/customer"),
            Some(json!({"customer_id": oakmont, "requester": "remove"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let tickets = |page: &Value| -> Vec<(Value, Value)> {
        page["remote_sessions"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .map(|entry| (entry["refused"].clone(), entry["ticket_number"].clone()))
            .collect()
    };
    assert_eq!(
        tickets(&of_asset(&admin, pc, None).await.1),
        [
            (json!("no_customer_access"), json!(theirs)),
            (json!("not_on_ticket"), json!(moving)),
            (json!("not_on_ticket"), json!(ours)),
        ]
    );
    assert_eq!(
        tickets(&of_asset(&lena, pc, None).await.1),
        [
            (json!("no_customer_access"), Value::Null),
            (json!("not_on_ticket"), Value::Null),
            (json!("not_on_ticket"), json!(ours)),
        ]
    );
}

/// An asset's page reads its remote sessions as Administration does: one the add-on said ended,
/// one ended at its link's end, one still open, and an attempt being opened that reads as
/// unanswered once its outcome is no longer waited for, as when the core stopped while it asked
/// the add-on.
#[sqlx::test]
async fn an_asset_s_page_reads_how_each_remote_session_went(db: PgPool) {
    let admin = Client::new(&db).await;
    let in_half_an_hour = in_an_hour() - time::Duration::minutes(30);
    let stub = stub(
        |_| Answer::Json(offering(&["desktop", "terminal", "files"], true)),
        move |reference| match reference {
            "hang" => LinkAnswer::Never,
            _ => LinkAnswer::Opened {
                id: format!("share-{reference}"),
                ends_at: match reference {
                    "past" => in_half_an_hour,
                    "on" => in_an_hour() + time::Duration::hours(2),
                    _ => in_an_hour(),
                },
            },
        },
    )
    .await;
    let scope = [crate::addons::REMOTE_SESSIONS_WRITE.to_owned()];
    let meshcentral = crate::addons::register(&db, "meshcentral", &stub.url, &[], &scope)
        .await
        .unwrap();
    // The add-on's calls reach the same core, whose clock the test moves.
    let meshcentral =
        Client::new_with_token(&db, &meshcentral.token, admin.agent).in_state(admin.state.clone());
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut assets = Vec::new();
    for (name, reference) in [
        ("PC-0001", "ended"),
        ("PC-0002", "past"),
        ("PC-0003", "on"),
        ("PC-0004", "hang"),
    ] {
        let asset = supplied_asset(&db, brightfield, name, "meshcentral", reference).await;
        if reference != "hang" {
            let (status, error) = open(&admin, asset, "meshcentral", "desktop", None).await;
            assert_eq!(status, StatusCode::CREATED, "{error}");
        }
        assets.push(asset);
    }
    let (status, body) = meshcentral
        .call(
            "POST",
            "/api/addon/remote-sessions/end",
            Some(json!({"id": "share-ended"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // The core stops while it waits for the add-on's link: the attempt is recorded, its outcome
    // never.
    let hang = assets[3];
    {
        let opening = open(&admin, hang, "meshcentral", "files", None);
        tokio::pin!(opening);
        let asked = async {
            while !stub.links.lock().unwrap().iter().any(|(r, ..)| r == "hang") {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            answer = &mut opening => panic!("the add-on never answers: {answer:?}"),
            () = asked => {}
        }
    }

    // Each asset's page against the record in Administration.
    let reads = async |admin: &Client| {
        let record = record(admin, "").await;
        let mut pages = Vec::new();
        for (asset, entry) in assets.iter().zip(record.iter().rev()) {
            let (status, page) = of_asset(admin, *asset, None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            let page = page["remote_sessions"].as_array().unwrap().clone();
            assert_eq!(page.len(), 1, "{page:?}");
            for field in [
                "id",
                "view",
                "started_at",
                "refused",
                "link_ends_at",
                "ended_at",
                "ended_by",
            ] {
                assert_eq!(page[0][field], entry[field], "{field} of {entry}");
            }
            pages.push(page[0].clone());
        }
        pages
    };
    let how = |pages: &[Value]| -> Vec<(Value, Value, Value)> {
        pages
            .iter()
            .map(|entry| {
                (
                    entry["refused"].clone(),
                    entry["ended_by"].clone(),
                    entry["ended_at"].clone(),
                )
            })
            .collect()
    };

    let now = reads(&admin).await;
    let ended_at = now[0]["ended_at"].clone();
    assert!(ended_at.is_string(), "{}", now[0]);
    assert_eq!(
        how(&now),
        [
            (Value::Null, json!("addon"), ended_at.clone()),
            (Value::Null, Value::Null, Value::Null),
            (Value::Null, Value::Null, Value::Null),
            (Value::Null, Value::Null, Value::Null),
        ]
    );
    assert!(now[3]["link_ends_at"].is_null(), "being opened: {}", now[3]);

    // An hour later the link of the one past has ended, and the attempt is no longer waited for.
    admin
        .state
        .clock
        .advance(std::time::Duration::from_secs(3600));
    let later = reads(&admin).await;
    let past = json!(in_half_an_hour.format(&Rfc3339).unwrap());
    assert_eq!(
        how(&later),
        [
            (Value::Null, json!("addon"), ended_at),
            (Value::Null, json!("link_end"), past),
            (Value::Null, Value::Null, Value::Null),
            (json!("unanswered"), Value::Null, Value::Null),
        ]
    );
    assert_eq!(later[3]["view"], "files");
}

/// The add-on that offers remote access is named to agents by the display name it gave: in the
/// record, on the asset's page, in the ticket's history and in the core's refusals.
#[sqlx::test]
async fn remote_access_names_the_addon_by_its_display_name(db: PgPool) {
    let admin = Client::new(&db).await;
    let ends_at = in_an_hour();
    let stub = stub(
        |_| Answer::Json(offering(&["desktop"], true)),
        move |_| LinkAnswer::Opened {
            id: "share-1".into(),
            ends_at,
        },
    )
    .await;
    let meshcentral = addon_at(&db, "meshcentral", &stub.url).await;
    let meshcentral = Client::new_with_token(&db, &meshcentral.token, admin.agent);
    let (status, body) = meshcentral
        .call(
            "PUT",
            "/api/addon/display-name",
            Some(json!({"display_name": "MeshCentral"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "pc").await;
    let number = testing::ticket(&db, brightfield, None, "<pc@brightfield.test>").await;
    let (status, body) = admin
        .call("PUT", &format!("/api/tickets/{number}/assets/{pc}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, error) = open(&admin, pc, "meshcentral", "desktop", Some(number)).await;
    assert_eq!(status, StatusCode::CREATED, "{error}");
    let (status, error) = open(&admin, pc, "meshcentral", "terminal", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        error,
        "The add-on MeshCentral offers no terminal on PC-0042."
    );

    let record = record(&admin, "").await;
    assert_eq!(
        record
            .iter()
            .map(|r| (r["addon"].clone(), r["addon_display_name"].clone()))
            .collect::<Vec<_>>(),
        [
            (json!("meshcentral"), json!("MeshCentral")),
            (json!("meshcentral"), json!("MeshCentral"))
        ]
    );
    let (status, page) = of_asset(&admin, pc, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        page["remote_sessions"][0]["addon_display_name"],
        "MeshCentral"
    );
    let ticket = admin.get(&format!("/api/tickets/{number}")).await;
    let opened = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "remote_session")
        .unwrap_or_else(|| panic!("no remote session in {ticket}"));
    assert_eq!(opened["addon"], "meshcentral");
    assert_eq!(opened["addon_display_name"], "MeshCentral");

    // Switched off, it is still named so.
    crate::addons::set_enabled(&db, "meshcentral", false)
        .await
        .unwrap();
    let (status, error) = open(&admin, pc, "meshcentral", "desktop", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error, "The add-on MeshCentral is switched off.");
}
