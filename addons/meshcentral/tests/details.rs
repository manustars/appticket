//! The live details of the assets of MeshCentral's devices and their links, and their states in
//! the asset list from the bulk read, as agents read them through the real core from the add-on,
//! against the MeshCentral in a container. Ignored by
//! default, since they need MeshCentral (`HD_TEST_MESHCENTRAL_URL`,
//! `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server (`DATABASE_URL`) and the core's
//! binary (`cargo build -p hd-core`); CI runs them.
//!
//! The test MeshCentral's devices are never online: its local devices, and the devices with an
//! agent seed.jq adds with the system information their agents would have sent. The state and
//! values of devices online, and MeshCentral's events, are tested without it, in
//! `src/details.rs`.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    Core, LOCAL_DEVICES, SEEDED_GROUP, SYSTEM, TestMeshCentral, ca_file, meshcentral_url,
};
use hd_addon_sdk::Verifier;
use hd_addon_sdk::live_details::TIMEOUT;
use hd_meshcentral::details::{self, Cache};
use hd_meshcentral::meshcentral::MeshCentral;
use hd_meshcentral::sync::Syncer;
use hd_meshcentral::watch;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use uuid::Uuid;

/// The domain's address as agents' browsers reach it, apart from the one the add-on connects to.
const PUBLIC: &str = "https://remote.example.com/";

/// Live details as the agents' page reads them: the state, the fields as `(English label,
/// Italian label, value)` and the links as `(English label, Italian label, URL)`.
type Read = (
    String,
    Vec<(String, String, String)>,
    Vec<(String, String, String)>,
);

/// The add-on's live details of each of the customer's assets as the agents' page reads them,
/// `None` when they are unavailable.
async fn live_details(core: &Core, customer: Uuid) -> Vec<Option<Read>> {
    let read = core
        .get(&format!("/api/customers/{customer}/assets/live-details"))
        .await;
    let text = |v: &Value, lang: &str| v["label"][lang].as_str().unwrap().to_owned();
    read.as_array()
        .unwrap()
        .iter()
        .filter(|d| d["addon"] == common::ADDON)
        .map(|d| {
            let details = &d["details"];
            if details.is_null() {
                return None;
            }
            Some((
                details["state"].as_str().unwrap().to_owned(),
                details["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| {
                        (
                            text(f, "en"),
                            text(f, "it"),
                            f["value"]["en"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect(),
                details["links"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| {
                        (
                            text(l, "en"),
                            text(l, "it"),
                            l["url"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect(),
            ))
        })
        .collect()
}

/// The live details of the customer's assets once `done` holds for them, within 30 seconds.
async fn live_details_once(
    core: &Core,
    customer: Uuid,
    done: impl Fn(&[Option<Read>]) -> bool,
) -> Vec<Option<Read>> {
    let started = Instant::now();
    loop {
        let read = live_details(core, customer).await;
        if done(&read) {
            return read;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the live details are still {read:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The add-on's answer to the core's signed read of `reference`, as the core makes it, and how
/// long it took.
async fn signed_read_of(
    url: &str,
    event_secret: &str,
    reference: &str,
) -> (reqwest::StatusCode, Duration) {
    // Made before the clock starts: only the add-on's answer is timed.
    let request = common::signed_read_request(url, event_secret, reference);
    let started = Instant::now();
    let status = request.send().await.unwrap().status();
    (status, started.elapsed())
}

/// The add-on as it runs: its answers to the core's reads of live details on a port of the
/// test's own, where the core was told the add-on is, from a cache that its persistent session
/// with `meshcentral` keeps; both stop when it is dropped.
struct Running {
    url: String,
    cache: Arc<Cache>,
    stop: Option<oneshot::Sender<()>>,
}

impl Running {
    async fn start(listener: TcpListener, event_secret: &str, meshcentral: MeshCentral) -> Running {
        let url = format!("http://{}", listener.local_addr().unwrap());
        let cache = Arc::new(Cache::new(PUBLIC));
        let app = details::router(cache.clone(), Verifier::new(event_secret));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(watch::run_until(meshcentral, cache.clone(), async {
            let _ = stopped.await;
        }));
        Running {
            url,
            cache,
            stop: Some(stop),
        }
    }

    fn syncer(&self, core: &Core, meshcentral: MeshCentral) -> Syncer {
        Syncer::new(core.addon(), meshcentral, SYSTEM, common::any_kind())
            .with_details(self.cache.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// The hex form of a device's id, as the links carry it, computed apart from the add-on.
fn hex(node: &str) -> String {
    use base64::Engine;
    let id = node.rsplit('/').next().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(id.replace('@', "+").replace('$', "/"))
        .unwrap();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A local device's only value: MeshCentral never connects to it, and gives no time.
fn offline() -> Vec<(String, String, String)> {
    vec![(
        "Connection".to_owned(),
        "Connessione".to_owned(),
        "Offline".to_owned(),
    )]
}

fn open_in_meshcentral(node: &str) -> Vec<(String, String, String)> {
    vec![(
        "Open in MeshCentral".to_owned(),
        "Apri in MeshCentral".to_owned(),
        format!("{PUBLIC}?gotonode={}&viewmode=10", hex(node)),
    )]
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn the_asset_of_a_device_in_a_covered_group_shows_its_live_details_and_link() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let nas = mc.local_device(&offices, "nas-01").await;
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    let addon = Running::start(listener, &core.event_secret, mc.meshcentral()).await;

    let round = addon.syncer(&core, mc.meshcentral()).run().await.unwrap();
    assert_eq!((round.created, round.refused), (1, 0), "{round:?}");
    // A local device is never online, has no OS, address or agent, and opens in MeshCentral.
    let read = live_details_once(&core, brightfield, |read| read.iter().all(Option::is_some)).await;
    assert_eq!(
        read,
        [Some((
            "warning".to_owned(),
            offline(),
            open_in_meshcentral(&nas)
        ))]
    );

    // From the cache, well within the core's wait; a reference the add-on does not know is not
    // found, nor is that of the device for another customer.
    let reference = format!("{nas}@{brightfield}");
    let (status, took) = signed_read_of(&addon.url, &core.event_secret, &reference).await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert!(took < TIMEOUT / 4, "{took:?}");
    for unknown in [
        format!("{nas}@{}", Uuid::new_v4()),
        format!("node//gone@{brightfield}"),
        "host-7".to_owned(),
    ] {
        assert_eq!(
            signed_read_of(&addon.url, &core.event_secret, &unknown)
                .await
                .0,
            reqwest::StatusCode::NOT_FOUND,
            "{unknown}"
        );
    }
    mc.clean_up().await;
}

/// A way to MeshCentral through a port of the test's own, which the test can cut: every
/// connection then closes, and new ones close at once, until it is mended.
struct Cable {
    url: String,
    cut: Arc<AtomicBool>,
    connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
}

impl Cable {
    async fn to_meshcentral() -> Cable {
        let target = url::Url::parse(&meshcentral_url()).unwrap();
        let to = format!(
            "{}:{}",
            target.host_str().unwrap(),
            target.port_or_known_default().unwrap()
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "https://127.0.0.1:{}/",
            listener.local_addr().unwrap().port()
        );
        let cut = Arc::new(AtomicBool::new(false));
        let connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>> = Arc::default();
        let (is_cut, open) = (cut.clone(), connections.clone());
        tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                if is_cut.load(Ordering::SeqCst) {
                    continue;
                }
                let to = to.clone();
                let task = tokio::spawn(async move {
                    if let Ok(mut outbound) = TcpStream::connect(&to).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                    }
                });
                open.lock().unwrap().push(task.abort_handle());
            }
        });
        Cable {
            url,
            cut,
            connections,
        }
    }

    fn cut(&self) {
        self.cut.store(true, Ordering::SeqCst);
        for connection in self.connections.lock().unwrap().drain(..) {
            connection.abort();
        }
    }

    fn mend(&self) {
        self.cut.store(false, Ordering::SeqCst);
    }
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn while_the_connection_to_meshcentral_is_down_the_live_details_are_unavailable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Harbor Lane offices", LOCAL_DEVICES).await;
    let nas = mc.local_device(&offices, "nas-02").await;
    let harbor = core.customer("Harbor Lane").await;
    core.reference(harbor, &mc.name("Harbor Lane offices"))
        .await;
    let cable = Cable::to_meshcentral().await;
    let through_cable = MeshCentral::new(
        &cable.url,
        Some(&ca_file()),
        mc.login.clone(),
        Duration::from_secs(30),
    )
    .unwrap();
    let addon = Running::start(listener, &core.event_secret, through_cable).await;
    addon.syncer(&core, mc.meshcentral()).run().await.unwrap();
    let up = [Some((
        "warning".to_owned(),
        offline(),
        open_in_meshcentral(&nas),
    ))];
    assert_eq!(
        live_details_once(&core, harbor, |read| read.iter().all(Option::is_some)).await,
        up
    );

    // Not the state the add-on had: none, answered at once.
    cable.cut();
    assert_eq!(
        live_details_once(&core, harbor, |read| read.iter().all(Option::is_none)).await,
        [None]
    );
    let (status, took) =
        signed_read_of(&addon.url, &core.event_secret, &format!("{nas}@{harbor}")).await;
    assert_eq!(status, reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert!(took < TIMEOUT / 4, "{took:?}");

    // Back once the add-on is connected again and has read the states anew.
    cable.mend();
    assert_eq!(
        live_details_once(&core, harbor, |read| read.iter().all(Option::is_some)).await,
        up
    );
    mc.clean_up().await;
}

/// The add-on's answer to the core's signed bulk read of its asset states, made as the core makes
/// it: its entries, and how long it took.
async fn bulk_read(url: &str, event_secret: &str) -> (Vec<Value>, Duration) {
    // Made before the clock starts: only the add-on's answer is timed.
    let request = common::signed_bulk_read_request(url, event_secret);
    let started = Instant::now();
    let response = request.send().await.unwrap();
    let took = started.elapsed();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let answer: Value = response.json().await.unwrap();
    (answer["assets"].as_array().unwrap().clone(), took)
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn the_asset_list_shows_the_state_of_a_device_from_the_bulk_read_without_asking_meshcentral()
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Oakmont offices", LOCAL_DEVICES).await;
    let nas = mc.local_device(&offices, "nas-03").await;
    let oakmont = core.customer("Oakmont").await;
    core.reference(oakmont, &mc.name("Oakmont offices")).await;
    // The persistent session through a cable of the test's own, which counts its connections.
    let cable = Cable::to_meshcentral().await;
    let through_cable = MeshCentral::new(
        &cable.url,
        Some(&ca_file()),
        mc.login.clone(),
        Duration::from_secs(30),
    )
    .unwrap();
    let addon = Running::start(listener, &core.event_secret, through_cable).await;

    // Before the first round the add-on knows no asset of its: no entries, not an error.
    assert_eq!(
        bulk_read(&addon.url, &core.event_secret).await.0,
        Vec::<Value>::new()
    );
    addon.syncer(&core, mc.meshcentral()).run().await.unwrap();
    // Once the persistent session has read the states again after the round: the local device,
    // never online, without a time, without remote access.
    let expected = vec![
        json!({"reference": format!("{nas}@{oakmont}"), "state": "warning",
                               "summary": {"en": "Offline", "it": "Offline"}}),
    ];
    let started = Instant::now();
    loop {
        let (read, _) = bulk_read(&addon.url, &core.event_secret).await;
        if read == expected {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the bulk read is still {read:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // From the cache, well within the core's wait, with no connection to MeshCentral per read.
    let connections = cable.connections.lock().unwrap().len();
    for _ in 0..5 {
        let (read, took) = bulk_read(&addon.url, &core.event_secret).await;
        assert_eq!(read, expected);
        assert!(took < hd_addon_sdk::asset_states::TIMEOUT / 4, "{took:?}");
    }
    assert_eq!(cable.connections.lock().unwrap().len(), connections);

    // Agents see it in the asset list: a warning from MeshCentral, saying why.
    let list = core.get(&format!("/api/assets?customer={oakmont}")).await;
    let asset = list
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == "nas-03")
        .unwrap_or_else(|| panic!("nas-03 is not in the list: {list}"));
    assert_eq!(asset["state"], "warning");
    assert_eq!(
        asset["state_by_addon"],
        json!([{"addon": common::ADDON, "addon_display_name": "MeshCentral", "state": "warning",
                "summary": {"en": "Offline", "it": "Offline"}}])
    );
    mc.clean_up().await;
}

/// The live details of the customer's asset `name` as the core reads them from the add-on, once
/// they have measures, within 30 seconds.
async fn with_measures(core: &Core, customer: Uuid, name: &str) -> Value {
    let assets = core.get(&format!("/api/customers/{customer}/assets")).await;
    let id = assets
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {assets}"))["id"]
        .clone();
    let started = Instant::now();
    loop {
        let read = core
            .get(&format!("/api/customers/{customer}/assets/live-details"))
            .await;
        let details = read
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["asset_id"] == id && d["addon"] == common::ADDON)
            .map(|d| d["details"].clone())
            .unwrap_or_default();
        if details["measures"].is_array() {
            return details;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the live details of {name} are still {details}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The measures of `details` as `(English label, value, max, unit, standard measure, as of)`, as
/// the core writes them, its numbers as numbers whatever their JSON form.
fn measures(details: &Value) -> Vec<(String, f64, f64, String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    details["measures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                text(&m["label"]["en"]),
                m["value"].as_f64().unwrap(),
                m["max"].as_f64().unwrap(),
                text(&m["unit"]),
                text(&m["measure"]),
                text(&m["as_of"]),
            )
        })
        .collect()
}

/// The value of the field labelled `label` in English, if any.
fn value_of<'a>(details: &'a Value, label: &str) -> Option<&'a str> {
    details["fields"]
        .as_array()?
        .iter()
        .find(|f| f["label"]["en"] == label)?["value"]["en"]
        .as_str()
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_shows_its_cpu_memory_and_local_volumes_as_of_when_its_agent_sent_them() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Core::start_at(&format!("http://{}", listener.local_addr().unwrap())).await;
    let mut mc = TestMeshCentral::connect().await;
    // Device Details alone.
    mc.seeded_group().await;
    let oakmont = core.customer("Oakmont").await;
    core.reference(oakmont, SEEDED_GROUP).await;
    let addon = Running::start(listener, &core.event_secret, mc.meshcentral()).await;
    let round = addon.syncer(&core, mc.meshcentral()).run().await.unwrap();
    assert_eq!(round.refused, 0, "{round:?}");

    // As seed.jq gives them, read by the persistent session after the round, as of when the
    // agents sent them, though the devices are offline.
    let sent = "2026-01-01T00:00:00Z".to_owned();
    let volume = |name: &str, used: f64, size: f64| {
        (
            format!("Volume {name}"),
            used,
            size,
            "bytes".to_owned(),
            format!("volume:{name}"),
            sent.clone(),
        )
    };
    let windows = with_measures(&core, oakmont, "ws-02").await;
    // Not E:, the CD drive.
    assert_eq!(
        measures(&windows),
        [volume("C:", 322_068_017_152.0, 509_722_226_688.0)]
    );
    assert_eq!(
        value_of(&windows, "Processor"),
        Some("Kestrel K5-1145 @ 2.60GHz")
    );
    assert_eq!(value_of(&windows, "Installed memory"), Some("8 GB"));
    assert_eq!(value_of(&windows, "Pending reboot"), Some("File Rename"));
    let linux = with_measures(&core, oakmont, "web-01").await;
    // Not the snap's image; in bytes from KiB.
    assert_eq!(
        measures(&linux),
        [volume("/", 42_194_624_512.0, 105_089_261_568.0)]
    );
    assert_eq!(
        value_of(&linux, "Processor"),
        Some("Kestrel K9-7300 16-Core Processor")
    );
    assert_eq!(value_of(&linux, "Installed memory"), Some("16 GB"));

    // Neither serial numbers, hardware identifiers nor BitLocker data.
    let answers = format!("{windows}{linux}");
    for held in [
        "HD-SEED-",
        "HD-BOARD-",
        "HD-MEM-",
        "3f6b1d2e-8a47-4c95-b0e3-5d18a7c4e926",
        "A7C2E5F1-4B38-4D6A-9E17-C8F03B2D6A54",
        "6E1C0B52-3A9D-4F27-8B40-D5C1E7A93F06",
        "118844-220077",
    ] {
        assert!(!answers.contains(held), "{held} in {answers}");
    }
    mc.clean_up().await;
}
