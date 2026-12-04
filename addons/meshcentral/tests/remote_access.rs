//! Remote access (ADR 0014): what the add-on answers the core's reads of live details and requests
//! for a link, with remote access off, as by default, and on.
//!
//! Without MeshCentral, on answers the cache gives as MeshCentral 1.3.2 shapes them: off, the
//! add-on answers as before remote access came; on, it offers the views and refuses an offline
//! device or an unknown asset before asking MeshCentral.
//!
//! Against the MeshCentral in a container (ignored by default, since they need
//! `HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE` and, through the core, the test
//! database server and the core's binary; CI runs them): an agent opening a view through the real
//! core gets a share of that one view of that device, labelled with their name, which the add-on
//! removes at its end; and the rights the add-on's account needs on each group. No device of the
//! test MeshCentral is ever online, and MeshCentral makes a share whether its device is online or
//! not: the tests tell the cache that the seeded device is online, as a `nodeconnect` would.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{
    AGENT_DEVICES, Core, SEEDED, SEEDED_GROUP, SYSTEM, TestMeshCentral, ca_file, meshcentral_url,
};
use hd_addon_sdk::Verifier;
use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
use hd_addon_sdk::remote_access::{Refusal, View};
use hd_addon_sdk::signature::{sign, signed_link_request, signed_read};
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn path(url: &str, reference: &str) -> String {
    format!(
        "{url}/assets/{}",
        url::form_urlencoded::byte_serialize(reference.as_bytes()).collect::<String>()
    )
}

/// The add-on's answer to the core's signed read of the live details of `reference`.
async fn read(url: &str, reference: &str) -> (reqwest::StatusCode, Value) {
    let now = now();
    let response = hd_addon_sdk::http_client(Duration::from_secs(10))
        .unwrap()
        .get(path(url, reference))
        .header(HEADER_TIMESTAMP, now.to_string())
        .header(
            HEADER_SIGNATURE,
            sign(SECRET, now, signed_read(reference).as_bytes()),
        )
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// The add-on's answer to the core's signed request for a link to `view` of `reference`.
async fn ask_link(url: &str, reference: &str, view: &str) -> (reqwest::StatusCode, Value) {
    let now = now();
    let body = json!({"view": view, "agent_name": "Ada Admin"}).to_string();
    let response = hd_addon_sdk::http_client(Duration::from_secs(20))
        .unwrap()
        .post(format!("{}/remote-access", path(url, reference)))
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

    // The link opens MeshCentral's page for the share, until the share is removed at its end.
    let page = browser().get(&url).send().await.unwrap();
    assert_eq!(page.status(), reqwest::StatusCode::OK);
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
