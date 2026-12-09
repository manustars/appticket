//! Remote access (ADR 0014): what the add-on answers the core's reads of live details, bulk reads
//! of asset states and requests for a link, with remote access off, as by default, and on.
//!
//! Without MeshCentral, on answers the cache gives as MeshCentral 1.3.2 shapes them: off, the
//! add-on answers as before remote access came; on, it offers the views, in live details and in
//! the bulk read alike, and refuses an offline device or an unknown asset before asking
//! MeshCentral.
//!
//! Against the MeshCentral in a container (ignored by default, since they need
//! `HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE` and, through the core, the test
//! database server and the core's binary; CI runs them): an agent opening a view through the real
//! core gets a share of that one view of that device, labelled with their name, which the add-on
//! removes at its end; the asset list shows the views offered on each device and how long it is
//! online; and the rights the add-on's account needs on each group. No device of the
//! test MeshCentral is ever online, and MeshCentral makes a share whether its device is online or
//! not: the tests tell the cache that the seeded device is online, as a `nodeconnect` would.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use common::{
    AGENT_DEVICES, Core, SEEDED, SEEDED_GROUP, SYSTEM, TestMeshCentral, ca_file, meshcentral_url,
};
use hd_addon_sdk::Verifier;
use hd_addon_sdk::api::{SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
use hd_addon_sdk::remote_access::{Refusal, View};
use hd_addon_sdk::signature::{sign, signed_link_request};
use hd_meshcentral::details::{self, Cache, states_of};
use hd_meshcentral::meshcentral::{LoginToken, MeshCentral};
use hd_meshcentral::remote::{self, LINK_DEADLINE, Links, Shares};
use hd_meshcentral::rights::{Lacking, Needs, REMOTE_ACCESS};
use hd_meshcentral::sync::{self, Syncer};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::net::TcpListener;
use uuid::Uuid;

const SECRET: &str = "remote-access-test-secret";
const CUSTOMER: Uuid = Uuid::from_u128(0x0b4a_6c2e_1f3d_4a5b_8c7d_9e0f_1a2b_3c4d);
const ONLINE: &str = "node//joIzLHIni5wwQ5YJ2Sv4SlYeFcXvr8C26ZWNDceifstyHxQoWmL3@hRqeYXmkhC9";
const OFFLINE: &str = "node//HKGLv6080wBsd3HaydaPML5Oo4CV5$xjmZncIPVmHJ8U6qkin71BbLK@J8$P5UiA";

fn reference(node: &str) -> String {
    sync::reference(node, CUSTOMER)
}

/// A cache, of an add-on with remote access on or off, after a round that supplies two devices
/// with an agent of one group, every view opened on it, one online and one offline, as `nodes`
/// lists them.
fn cache(remote_access: bool) -> Arc<Cache> {
    let mut cache = Cache::new("https://remote.example.com/");
    if remote_access {
        cache = cache.with_remote_access();
    }
    cache.round([reference(ONLINE), reference(OFFLINE)], []);
    cache.remote_views(HashMap::from([(
        "mesh//GroupOne".to_owned(),
        vec![View::Desktop, View::Terminal, View::Files],
    )]));
    cache.states(
        states_of(&json!({"action": "nodes", "nodes": {"mesh//GroupOne": [
            {"_id": ONLINE, "name": "web-01", "mtype": 2, "agent": {"ver": 2.5, "id": 6},
             "conn": 1, "agct": 1_796_385_600_000_u64},
            {"_id": OFFLINE, "name": "ws-02", "mtype": 2, "agent": {"ver": 2.5, "id": 4}}
        ]}}))
        .unwrap(),
    );
    cache.up();
    Arc::new(cache)
}

/// Serves `app` on a port of its own; answers its address.
async fn serve(app: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

/// The add-on's answer to the core's signed read of the live details of `reference`.
async fn read(url: &str, reference: &str) -> (reqwest::StatusCode, Value) {
    let response = common::signed_read_request(url, SECRET, reference)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// The add-on's answer to the core's signed request for a link to `view` of `reference`.
async fn ask_link(url: &str, reference: &str, view: &str) -> (reqwest::StatusCode, Value) {
    let now = common::unix_now();
    let body = json!({"view": view, "agent_name": "Ada Admin"}).to_string();
    let response = hd_addon_sdk::http_client(Duration::from_secs(20))
        .unwrap()
        .post(format!(
            "{}/remote-access",
            common::asset_path(url, reference)
        ))
        .header(HEADER_TIMESTAMP, now.to_string())
        .header(
            HEADER_SIGNATURE,
            sign(
                SECRET,
                now,
                &signed_link_request(reference, body.as_bytes()),
            ),
        )
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// A MeshCentral nothing answers at.
fn unreachable() -> MeshCentral {
    MeshCentral::new(
        "https://127.0.0.1:9/",
        None,
        LoginToken {
            user: "~t:nobody".into(),
            password: "none".into(),
        },
        Duration::from_secs(30),
    )
    .unwrap()
}

#[tokio::test]
async fn without_remote_access_the_add_on_answers_live_details_alone_as_before() {
    let url = serve(details::router(cache(false), Verifier::new(SECRET))).await;
    let (status, details) = read(&url, &reference(ONLINE)).await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(details["state"], "ok");
    assert!(details.get("remote_access").is_none(), "{details}");
    // MeshCentral's own Desktop, Terminal and Files, as before.
    assert_eq!(
        details["links"].as_array().map(Vec::len),
        Some(3),
        "{details}"
    );
    let (status, _) = ask_link(&url, &reference(ONLINE), "desktop").await;
    assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn with_remote_access_the_views_are_offered_and_what_cannot_open_is_refused_at_once() {
    let cache = cache(true);
    let links = Links::new(
        unreachable(),
        cache,
        Arc::new(Shares::default()),
        "https://remote.example.com/",
        60,
    );
    let url = serve(remote::router(Arc::new(links), Verifier::new(SECRET))).await;
    let (status, details) = read(&url, &reference(ONLINE)).await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(
        details["remote_access"],
        json!({"views": ["desktop", "terminal", "files"], "online": true})
    );
    // The views take the place of MeshCentral's own links, which go around the help desk.
    assert!(
        details
            .get("links")
            .is_none_or(|links| links.as_array().is_some_and(Vec::is_empty)),
        "{details}"
    );
    assert_eq!(
        read(&url, &reference(OFFLINE)).await.1["remote_access"]["online"],
        false
    );
    for (reference, view, refused) in [
        (reference(OFFLINE), "desktop", "offline"),
        ("node//gone@x".to_owned(), "desktop", "not_offered"),
        (reference(ONLINE), "webcam", "not_offered"),
    ] {
        let (status, answer) = ask_link(&url, &reference, view).await;
        assert_eq!(status, reqwest::StatusCode::CONFLICT, "{reference} {view}");
        assert_eq!(answer, json!({"refused": refused}));
    }
    // Offered and online, MeshCentral is asked, and failing to reach it is the add-on's failure,
    // in time for the core to read it.
    let started = std::time::Instant::now();
    let (status, _) = ask_link(&url, &reference(ONLINE), "terminal").await;
    assert_eq!(status, reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert!(started.elapsed() < LINK_DEADLINE + Duration::from_secs(1));
}

/// The add-on's answer to the core's signed bulk read of its asset states, by reference.
async fn bulk_read(url: &str) -> (reqwest::StatusCode, HashMap<String, Value>) {
    let response = common::signed_bulk_read_request(url, SECRET)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    let entries = answer["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            (
                entry["reference"].as_str().unwrap().to_owned(),
                entry.clone(),
            )
        })
        .collect();
    (status, entries)
}

#[tokio::test]
async fn the_bulk_read_answers_every_device_with_its_remote_access_from_the_cache_alone() {
    // With remote access on, as main.rs serves it, beside a MeshCentral nothing answers at: the
    // read never asks it.
    let links = Links::new(
        unreachable(),
        cache(true),
        Arc::new(Shares::default()),
        "https://remote.example.com/",
        60,
    );
    let url = serve(remote::router(Arc::new(links), Verifier::new(SECRET))).await;
    let (status, read) = bulk_read(&url).await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(read.len(), 2, "{read:?}");
    let online = &read[&reference(ONLINE)];
    assert_eq!(online["state"], "ok");
    assert!(
        online["summary"]["en"]
            .as_str()
            .is_some_and(|s| s.starts_with("online for ")),
        "{online}"
    );
    assert!(
        online["summary"]["it"]
            .as_str()
            .is_some_and(|s| s.starts_with("online da ")),
        "{online}"
    );
    assert_eq!(
        online["remote_access"],
        json!({"views": ["desktop", "terminal", "files"], "online": true})
    );
    // `nodes` does not say since when a device is offline, and no `lastconnects` came.
    assert_eq!(
        read[&reference(OFFLINE)],
        json!({"reference": reference(OFFLINE), "state": "warning",
               "summary": {"en": "Offline", "it": "Offline"},
               "remote_access": {"views": ["desktop", "terminal", "files"], "online": false}})
    );

    // Off, as by default: the same states, without remote access.
    let url = serve(details::router(cache(false), Verifier::new(SECRET))).await;
    let (status, read) = bulk_read(&url).await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(read.len(), 2, "{read:?}");
    assert!(
        read.values()
            .all(|entry| entry.get("remote_access").is_none()),
        "{read:?}"
    );
    assert_eq!(read[&reference(OFFLINE)]["state"], "warning");
}

#[tokio::test]
async fn the_bulk_read_is_signed_by_the_core_and_empty_until_the_states_are_known() {
    let cache = Arc::new(Cache::new("https://remote.example.com/"));
    let url = serve(details::router(cache.clone(), Verifier::new(SECRET))).await;
    // Before the first round: no entries, which the core shows as no answer.
    let (status, read) = bulk_read(&url).await;
    assert_eq!((status, read.len()), (reqwest::StatusCode::OK, 0));
    // A read not signed with the add-on's event secret is refused.
    let unsigned = common::signed_bulk_read_request(&url, "another-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);
}

/// A client of MeshCentral's own pages, trusting its root certificate.
fn browser() -> reqwest::Client {
    use tokio_rustls::rustls;
    use tokio_rustls::rustls::pki_types::CertificateDer;
    use tokio_rustls::rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(ca_file()).unwrap() {
        roots.add(cert.unwrap()).unwrap();
    }
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn an_agent_opens_one_view_of_a_device_through_a_share_removed_at_its_end() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addon_url = format!("http://{}", listener.local_addr().unwrap());
    let core = Core::start_at(&addon_url).await;
    let mut mc = TestMeshCentral::connect().await;
    mc.seeded_group_rights(REMOTE_ACCESS).await;
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, SEEDED_GROUP).await;

    // The add-on as it runs with remote access on, its devices' states read as its persistent
    // session reads them, the seeded web-01 then online.
    let public = format!("{}/", meshcentral_url().trim_end_matches('/'));
    let cache = Arc::new(Cache::new(&public).with_remote_access());
    Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, common::any_kind())
        .with_details(cache.clone())
        .with_remote_access()
        .run()
        .await
        .unwrap();
    let mut session = mc.meshcentral().connect().await.unwrap();
    let nodes = session.request(json!({"action": "nodes"})).await.unwrap();
    session.close().await;
    cache.states(states_of(&nodes).unwrap());
    cache.up();
    let (web, node, ..) = SEEDED[0];
    cache.event(
        &json!({"action": "nodeconnect", "nodeid": node, "conn": 1}),
        0,
    );
    let shares = Arc::new(Shares::default());
    let links = Links::new(mc.meshcentral(), cache, shares.clone(), &public, 60);
    let app = remote::router(Arc::new(links), Verifier::new(&core.event_secret));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let assets = core
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    let asset = assets
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == web)
        .unwrap_or_else(|| panic!("no asset {web} in {assets}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = OffsetDateTime::now_utc();
    let (status, opened) = core
        .call(
            "POST",
            &format!("/api/assets/{asset}/remote-sessions"),
            Some(json!({"addon": common::ADDON, "view": "desktop", "ticket_number": null})),
        )
        .await;
    assert!(status.is_success(), "{status}: {opened}");
    let url = opened["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with(&format!("{public}sharing?c=")), "{url}");
    let ends_at = OffsetDateTime::parse(opened["ends_at"].as_str().unwrap(), &Rfc3339).unwrap();
    let lifetime = ends_at - before;
    assert!(
        lifetime > time::Duration::minutes(59) && lifetime <= time::Duration::minutes(61),
        "{lifetime}"
    );

    // MeshCentral's share: that device, that one view, the agent's name, the group's consent
    // alone, the end the core was told, made by the add-on's account.
    let made: Vec<Value> = mc
        .device_shares(node)
        .await
        .into_iter()
        .filter(|s| s["userid"] == mc.user_id())
        .collect();
    assert_eq!(made.len(), 1, "{made:?}");
    let share = &made[0];
    assert_eq!(share["p"], 2);
    assert_eq!(share["guestName"], "Ada Admin (help desk)");
    assert_eq!(share["consent"], 0);
    assert_eq!(
        share["expireTime"].as_i64().unwrap(),
        i64::try_from(ends_at.unix_timestamp_nanos() / 1_000_000).unwrap()
    );
    assert!(share.get("viewOnly").is_none(), "{share}");
    let publicid = share["publicid"].as_str().unwrap();
    // The help desk's record names the share.
    let sessions = core.get("/api/admin/remote-sessions").await;
    assert_eq!(sessions[0]["addon_session_id"], publicid, "{sessions}");
    assert_eq!(sessions[0]["view"], "desktop");

    // The link opens MeshCentral's page for the share, until the share is removed at its end: the
    // device's own viewer, in a browser with no MeshCentral session, never MeshCentral's sign-in,
    // so no identity provider's sign-in stands between the agent and the view.
    let page = browser().get(&url).send().await.unwrap();
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let viewer = page.text().await.unwrap();
    assert!(viewer.contains(web), "not the viewer of {web}");
    assert!(!viewer.contains("type=password"), "a sign-in page");
    assert_eq!(
        shares
            .remove_due(&mc.meshcentral(), ends_at - time::Duration::seconds(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        shares.remove_due(&mc.meshcentral(), ends_at).await.unwrap(),
        1
    );
    let left: Vec<Value> = mc
        .device_shares(node)
        .await
        .into_iter()
        .filter(|s| s["publicid"] == publicid)
        .collect();
    assert_eq!(left, Vec::<Value>::new());
    let page = browser().get(&url).send().await.unwrap();
    assert_eq!(page.status(), reqwest::StatusCode::NOT_FOUND);
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn remote_access_is_offered_only_where_the_account_may_share_and_says_where_not() {
    let mut mc = TestMeshCentral::connect().await;
    // Device Details alone, as before remote access came.
    mc.group("Offices", AGENT_DEVICES).await;
    // No Terminal beside the rights remote access needs.
    let lab = mc
        .group_with_rights("Lab", AGENT_DEVICES, REMOTE_ACCESS | 0x200)
        .await;
    mc.seeded_group().await;

    let mut session = mc.meshcentral().connect().await.unwrap();
    let read = sync::read(&mut session, Needs::RemoteAccess).await.unwrap();
    // The rights remote access needs are not too many.
    assert_eq!(read.excess_rights, []);
    assert_eq!(
        read.remote_views,
        Some(HashMap::from([(lab, vec![View::Desktop, View::Files])]))
    );
    let mut lacking = vec![
        (mc.name("Offices"), Lacking::RemoteControlOrGuestSharing),
        (
            SEEDED_GROUP.to_owned(),
            Lacking::RemoteControlOrGuestSharing,
        ),
    ];
    lacking.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(read.lacking_remote_access, lacking);

    // Asked all the same, MeshCentral refuses a share on a group with Device Details alone.
    let refused = session
        .share(
            SEEDED[0].1,
            View::Desktop,
            "Ada Admin (help desk)",
            60,
            "https://remote.example.com/",
        )
        .await
        .unwrap();
    session.close().await;
    assert_eq!(refused, Err(Refusal::NoRights));
    mc.clean_up().await;
}

/// The add-on as it runs with remote access on, answering the core on `listener`: a round of the
/// groups customers cover, its devices' states read as its persistent session reads them, and each
/// device of `online` then online for the minutes given, as a `nodeconnect` tells it.
async fn run_with_remote_access(
    listener: TcpListener,
    core: &Core,
    mc: &TestMeshCentral,
    online: &[(&str, i64)],
) {
    let public = format!("{}/", meshcentral_url().trim_end_matches('/'));
    let cache = Arc::new(Cache::new(&public).with_remote_access());
    Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, common::any_kind())
        .with_details(cache.clone())
        .with_remote_access()
        .run()
        .await
        .unwrap();
    let mut session = mc.meshcentral().connect().await.unwrap();
    let nodes = session.request(json!({"action": "nodes"})).await.unwrap();
    session.close().await;
    cache.states(states_of(&nodes).unwrap());
    cache.up();
    let now = i64::try_from(common::unix_now()).unwrap() * 1000;
    for (node, minutes) in online {
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": node, "conn": 1,
                    "ct": now - minutes * 60_000}),
            now,
        );
    }
    let links = Links::new(
        mc.meshcentral(),
        cache,
        Arc::new(Shares::default()),
        &public,
        60,
    );
    let app = remote::router(Arc::new(links), Verifier::new(&core.event_secret));
    tokio::spawn(async move { axum::serve(listener, app).await });
}

/// The views remote access offers on a seeded device online.
fn every_view_online() -> Value {
    json!({"views": ["desktop", "terminal", "files"], "online": true})
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn the_asset_list_shows_how_long_a_device_is_online_and_its_remote_access_from_the_bulk_read()
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    mc.seeded_group_rights(REMOTE_ACCESS).await;
    let oakmont = core.customer("Oakmont").await;
    core.reference(oakmont, SEEDED_GROUP).await;
    // web-01 online for three and a half days.
    let (web, node, ..) = SEEDED[0];
    run_with_remote_access(listener, &core, &mc, &[(node, (3 * 24 + 12) * 60)]).await;

    // Every seeded device's asset has MeshCentral's state; web-01 is fine, with its views.
    let list = core.get(&format!("/api/assets?customer={oakmont}")).await;
    let assets = list.as_array().unwrap();
    assert!(!assets.is_empty(), "{list}");
    for asset in assets {
        let said = &asset["state_by_addon"];
        assert_eq!(said.as_array().map(Vec::len), Some(1), "{asset}");
        let said = &said[0];
        assert_eq!(said["addon"], common::ADDON);
        if asset["name"] == web {
            assert_eq!(
                said,
                &json!({"addon": common::ADDON, "addon_display_name": "MeshCentral", "state": "ok",
                        "summary": {"en": "online for 3 days", "it": "online da 3 giorni"},
                        "remote_access": every_view_online()})
            );
            assert_eq!(asset["state"], "ok");
        } else {
            // Offline, shown but not open.
            assert_eq!(said["state"], "warning", "{asset}");
            assert_eq!(said["remote_access"]["online"], false, "{asset}");
        }
    }
    assert!(
        assets.iter().any(|asset| asset["name"] == web),
        "no {web} in {list}"
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_linked_to_an_asset_the_customer_had_is_in_the_bulk_read_as_one_supplied() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    mc.seeded_group_rights(REMOTE_ACCESS).await;
    let oakmont = core.customer("Oakmont").await;
    core.reference(oakmont, SEEDED_GROUP).await;
    // ws-02 as another add-on supplied it before, under another name, with its hardware UUID.
    let (_, node, _, uuid) = SEEDED[1];
    core.other_addon("monitoring")
        .supply_asset(&SuppliedAsset {
            reference: "host-20417".into(),
            customer_id: oakmont,
            details: SuppliedDetails {
                kind: "Desktop".into(),
                name: "PC-RECEPTION".into(),
                serial_number: None,
                hardware_uuid: uuid.map(str::to_owned),
                site: None,
            },
        })
        .await
        .unwrap();
    // The round proposes the link rather than supply ws-02, then online for two and a half hours.
    run_with_remote_access(listener, &core, &mc, &[(node, 150)]).await;
    let proposals = core
        .get(&format!("/api/customers/{oakmont}/asset-link-proposals"))
        .await;
    let proposals = proposals.as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["reference"], format!("{node}@{oakmont}"));
    let id = proposals[0]["id"].as_str().unwrap();
    let (status, accepted) = core
        .call(
            "POST",
            &format!("/api/asset-link-proposals/{id}/accept"),
            None,
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::NO_CONTENT, "{accepted}");

    // The other add-on's asset, now linked to MeshCentral by the proposal's reference, has
    // MeshCentral's state, summary and views beside what its source says.
    let list = core.get(&format!("/api/assets?customer={oakmont}")).await;
    let asset = list
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == "PC-RECEPTION")
        .unwrap_or_else(|| panic!("PC-RECEPTION is not in the list: {list}"));
    assert_eq!(asset["source_addon"], "monitoring", "{asset}");
    let from_meshcentral: Vec<&Value> = asset["state_by_addon"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|said| said["addon"] == common::ADDON)
        .collect();
    assert_eq!(
        from_meshcentral,
        [
            &json!({"addon": common::ADDON, "addon_display_name": "MeshCentral", "state": "ok",
                 "summary": {"en": "online for 2 hours", "it": "online da 2 ore"},
                 "remote_access": every_view_online()})
        ],
        "{asset}"
    );
    mc.clean_up().await;
}
