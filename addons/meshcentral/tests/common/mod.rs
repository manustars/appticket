//! The real core and the MeshCentral in a container, for the tests of the add-on against both.
//!
//! The core is the `hd` binary of this workspace (`cargo build -p hd-core`, or the one
//! `HD_TEST_CORE_BIN` names), run as an install runs it, on a database of its own made on the
//! test server of `DATABASE_URL` and dropped afterwards. MeshCentral is the one at
//! `HD_TEST_MESHCENTRAL_URL` (by default the one `compose.yaml` starts, on 127.0.0.1:55443), its
//! TLS verified against the root certificate in the file `HD_TEST_MESHCENTRAL_CA_FILE` names,
//! signed in as its administrator `admin` (password `HD_TEST_MESHCENTRAL_ADMIN_PASSWORD`, by
//! default the one of `compose.yaml`). Each test makes its own account for the add-on, with a
//! login token, and its own device groups and devices, named after a prefix of its own, which it
//! removes at the end.

#![allow(dead_code)]

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hd_addon_sdk::Client;
use hd_meshcentral::meshcentral::{LoginToken, MeshCentral, Session};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use uuid::Uuid;

/// Seconds since 1970, as the core's signatures carry them.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The add-on's address of the asset of `reference`, under its `url`, with the reference
/// percent-encoded as one path segment, as the core makes it.
pub fn asset_path(url: &str, reference: &str) -> String {
    format!(
        "{url}/assets/{}",
        url::form_urlencoded::byte_serialize(reference.as_bytes()).collect::<String>()
    )
}

/// The core's read of the live details of `reference` from the add-on at `url`, signed with
/// `event_secret` as the core signs it, ready to send.
pub fn signed_read_request(
    url: &str,
    event_secret: &str,
    reference: &str,
) -> reqwest::RequestBuilder {
    use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
    use hd_addon_sdk::signature::{sign, signed_read};
    let now = unix_now();
    hd_addon_sdk::http_client(Duration::from_secs(10))
        .unwrap()
        .get(asset_path(url, reference))
        .header(HEADER_TIMESTAMP, now.to_string())
        .header(
            HEADER_SIGNATURE,
            sign(event_secret, now, signed_read(reference).as_bytes()),
        )
}

/// The core's bulk read of the asset states of the add-on at `url`, `GET <url>/assets`, signed with
/// `event_secret` as the core signs it, ready to send.
pub fn signed_bulk_read_request(url: &str, event_secret: &str) -> reqwest::RequestBuilder {
    use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
    use hd_addon_sdk::signature::{SIGNED_BULK_READ, sign};
    let now = unix_now();
    hd_addon_sdk::http_client(Duration::from_secs(10))
        .unwrap()
        .get(format!("{url}/assets"))
        .header(HEADER_TIMESTAMP, now.to_string())
        .header(
            HEADER_SIGNATURE,
            sign(event_secret, now, SIGNED_BULK_READ.as_bytes()),
        )
}

/// The address of the MeshCentral the tests use.
pub fn meshcentral_url() -> String {
    std::env::var("HD_TEST_MESHCENTRAL_URL").unwrap_or_else(|_| "https://127.0.0.1:55443".into())
}

/// The file holding the root certificate of the MeshCentral the tests use.
pub fn ca_file() -> PathBuf {
    std::env::var("HD_TEST_MESHCENTRAL_CA_FILE")
        .map(PathBuf::from)
        .expect(
            "HD_TEST_MESHCENTRAL_CA_FILE names the file holding MeshCentral's root certificate: \
             copy it out with `podman compose exec meshcentral cat \
             /opt/meshcentral/meshcentral-data/root-cert-public.crt`",
        )
}

/// The add-on's MeshCentral on the test MeshCentral's domain `domain` (`paged`, `keyed` or
/// `twofactor` of `dev/meshcentral/config.json`, the domains the add-on does not work on),
/// signed in as the account `hd-addon` that `compose.yaml`'s `meshcentral-accounts` makes on
/// each, with the administrator's password: those domains are told apart before the add-on reads
/// anything, whatever it signs in with.
pub fn on_domain(domain: &str) -> MeshCentral {
    let url = format!("{}/{domain}/", meshcentral_url().trim_end_matches('/'));
    let login = LoginToken {
        user: "hd-addon".into(),
        password: admin_password(),
    };
    MeshCentral::new(&url, Some(&ca_file()), login, Duration::from_secs(30)).unwrap()
}

fn admin_password() -> String {
    std::env::var("HD_TEST_MESHCENTRAL_ADMIN_PASSWORD")
        .unwrap_or_else(|_| "meshcentral-dev-admin".into())
}

fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .or_else(|_| dotenvy::var("DATABASE_URL"))
        .expect("DATABASE_URL is set for the tests")
}

/// The `hd` binary of this workspace, next to the test's own directory.
fn hd_binary() -> PathBuf {
    if let Ok(path) = std::env::var("HD_TEST_CORE_BIN") {
        return PathBuf::from(path);
    }
    // The test runs from somewhere below target/<profile>, where cargo puts `hd`.
    let exe = std::env::current_exe().unwrap();
    let name = format!("hd{}", std::env::consts::EXE_SUFFIX);
    exe.ancestors()
        .skip(1)
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!(
                "no {name} above {}: build the core first with `cargo build -p hd-core`, or \
                 name it in HD_TEST_CORE_BIN",
                exe.display()
            )
        })
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The `hd` command with `args`, run in `dir` with the core's database and port and nothing else
/// of the test's environment.
fn hd_command(dir: &std::path::Path, database_url: &str, port: u16, args: &[&str]) -> Command {
    let mut command = Command::new(hd_binary());
    command.args(args).current_dir(dir).env_clear();
    for name in ["PATH", "SystemRoot", "SYSTEMROOT", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("HD_DATABASE_URL", database_url)
        .env("HD_LISTEN", format!("127.0.0.1:{port}"))
        .env("HD_AGENT_PASSWORD", PASSWORD)
        .env("HD_LOG", "warn");
    command
}

/// Runs an `hd` command, which must succeed; answers what it printed.
fn run_hd(mut command: Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "hd {:?}: {}",
        command.get_args().collect::<Vec<_>>(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

const AGENT: &str = "ada.admin@example.com";
const PASSWORD: &str = "meshcentral-test-password";
/// The add-on's name on the core.
pub const ADDON: &str = "meshcentral";
/// The add-on's system, as external references name it.
pub const SYSTEM: &str = "MeshCentral";

/// The asset kinds of the tests that are not about kinds: every device a desktop.
pub fn any_kind() -> hd_meshcentral::kinds::Kinds {
    hd_meshcentral::kinds::Kinds {
        rules: vec![],
        default: "Desktop".into(),
    }
}

/// An asset of a customer, as agents see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub kind: String,
    /// The reference its source knows it by.
    pub reference: Option<String>,
    /// The add-on it comes from.
    pub source: Option<String>,
    /// Its own site's name, and its holder's: the add-on gives neither.
    pub site: Option<String>,
    pub holder: Option<String>,
    pub serial_number: Option<String>,
    /// As the core keeps it.
    pub hardware_uuid: Option<String>,
    pub retired: bool,
}

impl Asset {
    /// An asset the add-on supplies, of `kind`, with the reference of the device `node` of
    /// `customer`.
    pub fn supplied(name: &str, kind: &str, node: &str, customer: Uuid, retired: bool) -> Asset {
        Asset {
            name: name.to_owned(),
            kind: kind.to_owned(),
            reference: Some(format!("{node}@{customer}")),
            source: Some(ADDON.to_owned()),
            site: None,
            holder: None,
            serial_number: None,
            hardware_uuid: None,
            retired,
        }
    }

    /// The asset with the serial number `serial`.
    pub fn with_serial(self, serial: &str) -> Asset {
        Asset {
            serial_number: Some(serial.to_owned()),
            ..self
        }
    }

    /// The asset with the hardware UUID `uuid`.
    pub fn with_hardware_uuid(self, uuid: &str) -> Asset {
        Asset {
            hardware_uuid: Some(uuid.to_owned()),
            ..self
        }
    }
}

/// The core, running with a database of its own, an administrator signed in and the add-on
/// registered; both stopped and dropped with it.
pub struct Core {
    pub url: String,
    /// The add-on's token.
    pub token: String,
    /// The add-on's event secret, which the core signs its reads of live details with.
    pub event_secret: String,
    http: reqwest::Client,
    cookie: String,
    process: Child,
    database: String,
    database_url: String,
    port: u16,
    dir: PathBuf,
}

impl Core {
    pub async fn start() -> Core {
        Core::start_at("http://127.0.0.1:9").await
    }

    /// The core, with the add-on registered at `addon_url`, where it asks for live details.
    pub async fn start_at(addon_url: &str) -> Core {
        let database = format!("hd_meshcentral_{}", Uuid::new_v4().simple());
        let mut admin = PgConnection::connect(&database_url()).await.unwrap();
        sqlx::raw_sql(AssertSqlSafe(format!(r#"CREATE DATABASE "{database}""#)))
            .execute(&mut admin)
            .await
            .unwrap();
        let mut url = url::Url::parse(&database_url()).unwrap();
        url.set_path(&database);
        let database_url = url.to_string();
        let dir = std::env::temp_dir().join(format!("hd-meshcentral-core-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = free_port();
        let hd = |args: &[&str]| hd_command(&dir, &database_url, port, args);
        let run = |args: &[&str]| run_hd(hd(args));
        run(&["migrate"]);
        run(&["agent", "add", AGENT, "--name", "Ada Admin"]);
        let added = run(&[
            "addon",
            "add",
            ADDON,
            "--url",
            addon_url,
            "--scope",
            "directory:read",
            "--scope",
            "names:write",
            "--scope",
            "conflicts:write",
            "--scope",
            "catalog:write",
        ]);
        let token = added
            .lines()
            .find_map(|l| l.strip_prefix("token: "))
            .expect("hd addon add prints the token")
            .trim()
            .to_owned();
        let event_secret = added
            .lines()
            .find_map(|l| l.strip_prefix("event secret: "))
            .expect("hd addon add prints the event secret")
            .trim()
            .to_owned();
        let http = hd_addon_sdk::http_client(Duration::from_secs(30)).unwrap();
        // Its log in a file, not in the test's output, whose pipe it would hold open.
        let log = dir.join("core.log");
        let process = hd(&["serve"])
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut core = Core {
            url: format!("http://127.0.0.1:{port}"),
            token,
            event_secret,
            http,
            cookie: String::new(),
            process,
            database,
            database_url,
            port,
            dir,
        };
        let started = Instant::now();
        loop {
            if let Ok(r) = core
                .http
                .get(format!("{}/api/health", core.url))
                .send()
                .await
                && r.status().is_success()
            {
                break;
            }
            assert!(
                core.process.try_wait().unwrap().is_none(),
                "the core stopped at startup: {}",
                std::fs::read_to_string(&log).unwrap_or_default()
            );
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the core does not answer"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let signed_in = core
            .http
            .post(format!("{}/api/session", core.url))
            .json(&json!({"email": AGENT, "password": PASSWORD}))
            .send()
            .await
            .unwrap();
        assert!(signed_in.status().is_success(), "signing in");
        // The session cookie is Secure: the tests send it back themselves over plain HTTP.
        core.cookie = signed_in
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("hd_session="))
            .and_then(|v| v.split(';').next())
            .expect("a session cookie")
            .to_owned();
        core
    }

    /// The add-on's client of the core's API.
    pub fn addon(&self) -> Client {
        Client::new(&self.url, &self.token).unwrap()
    }

    /// Registers another add-on, `name`, that supplies assets, and answers its client of the
    /// core's API.
    pub fn other_addon(&self, name: &str) -> Client {
        let command = hd_command(
            &self.dir,
            &self.database_url,
            self.port,
            &[
                "addon",
                "add",
                name,
                "--url",
                "http://127.0.0.1:9",
                "--scope",
                "directory:read",
                "--scope",
                "catalog:write",
            ],
        );
        let added = run_hd(command);
        let token = added
            .lines()
            .find_map(|l| l.strip_prefix("token: "))
            .expect("hd addon add prints the token")
            .trim()
            .to_owned();
        Client::new(&self.url, &token).unwrap()
    }

    /// Calls the agents' API as the administrator.
    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method.parse().unwrap(), format!("{}{path}", self.url))
            .header(reqwest::header::COOKIE, &self.cookie);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str) -> Value {
        let (status, json) = self.call("GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {json}");
        json
    }

    /// POSTs `body` and answers the id of what it created.
    pub async fn create(&self, path: &str, body: Value) -> Uuid {
        let (status, json) = self.call("POST", path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "POST {path}: {json}");
        json["id"].as_str().unwrap().parse().unwrap()
    }

    pub async fn customer(&self, name: &str) -> Uuid {
        self.create("/api/customers/all", json!({"name": name}))
            .await
    }

    /// The id of the asset kind called `name`, from the list a help desk installed new starts
    /// with.
    pub async fn asset_kind(&self, name: &str) -> Uuid {
        let kinds = self.get("/api/asset-kinds").await;
        let kind = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["name"] == name)
            .unwrap_or_else(|| panic!("no asset kind called {name} in {kinds}"));
        kind["id"].as_str().unwrap().parse().unwrap()
    }

    /// The customer's assets, retired ones included, by name, as agents see them.
    pub async fn assets(&self, customer: Uuid) -> Vec<Asset> {
        let assets = self.get(&format!("/api/customers/{customer}/assets")).await;
        let mut listed: Vec<Asset> = assets
            .as_array()
            .unwrap()
            .iter()
            .map(|a| Asset {
                name: a["name"].as_str().unwrap().to_owned(),
                kind: a["kind"].as_str().unwrap().to_owned(),
                reference: a["reference"].as_str().map(str::to_owned),
                source: a["source_addon"].as_str().map(str::to_owned),
                site: a["site"]["name"].as_str().map(str::to_owned),
                holder: a["holder"]["id"].as_str().map(str::to_owned),
                serial_number: a["serial_number"].as_str().map(str::to_owned),
                hardware_uuid: a["hardware_uuid"].as_str().map(str::to_owned),
                retired: !a["retired_at"].is_null(),
            })
            .collect();
        listed.sort_by(|a, b| (&a.name, a.retired).cmp(&(&b.name, b.retired)));
        listed
    }

    /// Gives the customer an external reference in the add-on's system; answers its id.
    pub async fn reference(&self, customer: Uuid, name: &str) -> Uuid {
        self.create(
            &format!("/api/customers/{customer}/external-references"),
            json!({"system": SYSTEM, "name": name}),
        )
        .await
    }

    /// Takes the external reference `id` from its customer, as agents do.
    pub async fn remove_reference(&self, id: Uuid) {
        let path = format!("/api/external-references/{id}");
        let (status, json) = self.call("DELETE", &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "DELETE {path}: {json}");
    }

    /// The names of the add-on's latest name list that start with `prefix`, with the one each
    /// is nested in, as agents pick them.
    pub async fn listed(&self, prefix: &str) -> Vec<(String, Option<String>)> {
        let lists = self.get("/api/external-references/names").await;
        let list = lists
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["addon"] == ADDON)
            .unwrap_or_else(|| panic!("no list of {ADDON} in {lists}"));
        assert_eq!(list["system"], SYSTEM);
        list["names"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["name"].as_str().unwrap().starts_with(prefix))
            .map(|n| {
                (
                    n["name"].as_str().unwrap().to_owned(),
                    n["parent"].as_str().map(str::to_owned),
                )
            })
            .collect()
    }

    /// The add-on's state, as those who manage add-ons read it.
    pub async fn state(&self) -> Value {
        let addons = self.get("/api/admin/addons").await;
        addons
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == ADDON)
            .unwrap_or_else(|| panic!("no add-on {ADDON} in {addons}"))
            .clone()
    }

    /// The sentences of the conflicts in the add-on's state, in the order the add-on sent them.
    pub async fn conflicts(&self) -> Vec<Value> {
        self.state().await["conflicts"]["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["sentence"].clone())
            .collect()
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let database = self.database.clone();
        // Not on the test's runtime, which may be the one dropping this.
        let dropped = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let mut admin = PgConnection::connect(&database_url()).await?;
                    sqlx::raw_sql(AssertSqlSafe(format!(
                        r#"DROP DATABASE IF EXISTS "{database}" WITH (FORCE)"#
                    )))
                    .execute(&mut admin)
                    .await
                    .map(|_| ())
                })
        })
        .join();
        if !matches!(dropped, Ok(Ok(()))) {
            eprintln!("dropping {} failed", self.database);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Device Details, the only right the add-on's account has on a group (`docs/research/
/// meshcentral.md`, section 2).
pub const DEVICE_DETAILS: u64 = 0x0010_0000;
/// A group of agentless devices, which a test adds devices to without a MeshAgent.
pub const LOCAL_DEVICES: u64 = 3;
/// A group of MeshAgent devices.
pub const AGENT_DEVICES: u64 = 2;
/// The agent types of a local device's OS: Windows x86-64, Linux x86-64 and macOS ARM-64
/// (`docs/research/meshcentral.md`, section 6).
pub const WINDOWS: u64 = 4;
pub const LINUX: u64 = 6;
pub const MACOS: u64 = 29;

/// The device group of the devices with an agent that `dev/meshcentral/seed.jq` adds to the test
/// MeshCentral, with their system info, since no command adds them while it runs.
pub const SEEDED_GROUP: &str = "Seeded MeshAgent devices";
pub const SEEDED_GROUP_ID: &str =
    "mesh//qQnu1xn1hE7oFEnPqAj3$DMleyxofXMu9iKo3tdUYrYfnKp3OSAkxH5wr3iCiqw4";
/// Its devices, as seed.jq writes them: a name, a node id, and the serial number and hardware UUID
/// the add-on should supply for each, the latter as the core keeps it. web-01, Linux, has a BIOS
/// serial and a hardware UUID in lower case; ws-02, Windows, the placeholder "To be filled by
/// O.E.M." in its chassis serial, a BIOS serial and a hardware UUID in upper case; mac-03, macOS, a
/// board serial and no hardware UUID; nas-04, Linux, zeros in its BIOS serial, a DMI chassis serial
/// and a placeholder hardware UUID, which the core stores as none. Each has a board serial too, but
/// the Mac. web-01 and ws-02 also have a CPU, memory and volumes, and ws-02 a pending reboot and
/// BitLocker data. new-05, Linux, has no system info yet.
pub const SEEDED: [(&str, &str, Option<&str>, Option<&str>); 5] = [
    (
        "web-01",
        "node//joIzLHIni5wwQ5YJ2Sv4SlYeFcXvr8C26ZWNDceifstyHxQoWmL3@hRqeYXmkhC9",
        Some("HD-SEED-0001"),
        Some("3f6b1d2e-8a47-4c95-b0e3-5d18a7c4e926"),
    ),
    (
        "ws-02",
        "node//HKGLv6080wBsd3HaydaPML5Oo4CV5$xjmZncIPVmHJ8U6qkin71BbLK@J8$P5UiA",
        Some("HD-SEED-0002"),
        Some("a7c2e5f1-4b38-4d6a-9e17-c8f03b2d6a54"),
    ),
    (
        "mac-03",
        "node//$wvqsmyoP@TLDdZtw59Gm6CA2NJYadZR5IJWi2hDEYJieJTXNyAC9i$0iE0Q81DI",
        Some("HD-SEED-0003"),
        None,
    ),
    (
        "nas-04",
        "node//pVDGhKnrb7DOorgtYbpMh0pcjqFAh0$VIOLmpZQATWz43lUgDhVxGVZWzQFp8KSy",
        Some("HD-SEED-0004"),
        None,
    ),
    (
        "new-05",
        "node//s@NvIEqqNI65ERERhsfExwMnyGuvoj3koA40nzZbNBTubU3ggFgQK3W@3OHRJ1gJ",
        None,
        None,
    ),
];
/// When new-05's agent first connected, 2026-01-01T00:00:00Z, in milliseconds.
pub const SEEDED_FIRST_CONNECT: u64 = 1_767_225_600_000;

/// A session of the account `user` with `password`: the administrator's, or the add-on's account
/// before it has its login token. The add-on itself signs in only with a login token.
async fn sign_in(user: &str, password: &str) -> Session {
    let url = meshcentral_url();
    let login = LoginToken {
        user: user.to_owned(),
        password: password.to_owned(),
    };
    MeshCentral::new(&url, Some(&ca_file()), login, Duration::from_secs(30))
        .unwrap()
        .connect()
        .await
        .unwrap_or_else(|e| panic!("signing in to MeshCentral at {url} as {user}: {e}"))
}

/// Sends a command, with a `responseid` so that every handler answers, and answers the reply,
/// which must not carry an error in `result` (`addmeshuser` says what it did there instead: its
/// caller reads `success`).
async fn command(session: &mut Session, mut command: Value) -> Value {
    command["responseid"] = json!("hd-test");
    let reply = session.request(command.clone()).await.unwrap();
    if let Some(result) = reply["result"].as_str()
        && command["action"] != "addmeshuser"
    {
        assert!(
            result.eq_ignore_ascii_case("ok"),
            "{command} was refused: {reply}"
        );
    }
    reply
}

/// The MeshCentral of the tests, signed in as its administrator, with an account of the test's
/// own for the add-on, its login token, and a prefix of the test's own for the device groups it
/// creates.
pub struct TestMeshCentral {
    admin: Session,
    pub prefix: String,
    /// The add-on's account, such as `t1a2b3c4d-addon`.
    pub account: String,
    pub login: LoginToken,
    groups: Vec<String>,
}

impl TestMeshCentral {
    pub async fn connect() -> TestMeshCentral {
        let mut admin = sign_in("admin", &admin_password()).await;
        let prefix = format!("T{}", &Uuid::new_v4().simple().to_string()[..8]);
        let account = format!("{}-addon", prefix.to_lowercase());
        let password = Uuid::new_v4().simple().to_string();
        command(
            &mut admin,
            json!({"action": "adduser", "username": account, "pass": password}),
        )
        .await;
        // The account makes its own login token: MeshCentral makes one only for the account
        // signed in.
        let mut own = sign_in(&account, &password).await;
        let token = command(
            &mut own,
            json!({"action": "createLoginToken", "name": format!("{prefix} add-on test"),
                   "expire": 60}),
        )
        .await;
        own.close().await;
        TestMeshCentral {
            admin,
            login: LoginToken {
                user: token["tokenUser"].as_str().unwrap().to_owned(),
                password: token["tokenPass"].as_str().unwrap().to_owned(),
            },
            prefix,
            account,
            groups: vec![],
        }
    }

    /// The add-on's account as MeshCentral's commands and records name it, `user//<account>`.
    pub fn user_id(&self) -> String {
        format!("user//{}", self.account)
    }

    /// `name` with the test's prefix.
    pub fn name(&self, name: &str) -> String {
        format!("{} {name}", self.prefix)
    }

    /// The add-on's MeshCentral, signing in with the test account's login token.
    pub fn meshcentral(&self) -> MeshCentral {
        MeshCentral::new(
            &meshcentral_url(),
            Some(&ca_file()),
            self.login.clone(),
            Duration::from_secs(30),
        )
        .unwrap()
    }

    /// A device group named `name` after the prefix, of `kind` ([`LOCAL_DEVICES`] or
    /// [`AGENT_DEVICES`]), that the add-on's account does not see; answers its id.
    pub async fn hidden_group(&mut self, name: &str, kind: u64) -> String {
        let meshname = self.name(name);
        let created = command(
            &mut self.admin,
            json!({"action": "createmesh", "meshname": meshname, "meshtype": kind}),
        )
        .await;
        let id = created["meshid"].as_str().unwrap().to_owned();
        self.groups.push(id.clone());
        id
    }

    /// A device group named `name` after the prefix, of `kind`, that the add-on's account sees
    /// with the right Device Details alone; answers its id.
    pub async fn group(&mut self, name: &str, kind: u64) -> String {
        self.group_with_rights(name, kind, DEVICE_DETAILS).await
    }

    /// A device group named `name` after the prefix, of `kind`, that the add-on's account sees
    /// with `rights`, given with `addmeshuser` as `grant-device-details.js` gives Device Details;
    /// answers its id.
    pub async fn group_with_rights(&mut self, name: &str, kind: u64, rights: u64) -> String {
        let id = self.hidden_group(name, kind).await;
        let user = self.user_id();
        let linked = command(
            &mut self.admin,
            json!({"action": "addmeshuser", "meshid": id, "userids": [user],
                   "meshadmin": rights}),
        )
        .await;
        assert_eq!(linked["success"], 1, "{linked}");
        id
    }

    /// Links the add-on's account, with Device Details alone, to the group of the devices with an
    /// agent of `dev/meshcentral/seed.jq` ([`SEEDED_GROUP`]), which every test may see at once
    /// and none removes; answers its id.
    pub async fn seeded_group(&mut self) -> String {
        self.seeded_group_rights(DEVICE_DETAILS).await;
        SEEDED_GROUP_ID.to_owned()
    }

    /// Links the add-on's account to the seeded group with `rights`, or gives its link those
    /// rights.
    pub async fn seeded_group_rights(&mut self, rights: u64) {
        let user = self.user_id();
        let linked = command(
            &mut self.admin,
            json!({"action": "addmeshuser", "meshid": SEEDED_GROUP_ID, "userids": [user],
                   "meshadmin": rights}),
        )
        .await;
        assert_eq!(
            linked["success"], 1,
            "linking the seeded group, which compose.yaml's meshcentral-accounts adds to a new \
             volume: {linked}"
        );
    }

    /// Gives the add-on's account the MeshCentral server rights (`siteadmin`) `rights`.
    pub async fn give_server_rights(&mut self, rights: u64) {
        let user = self.user_id();
        let edited = command(
            &mut self.admin,
            json!({"action": "edituser", "id": user, "siteadmin": rights}),
        )
        .await;
        assert_eq!(edited["result"], "ok", "{edited}");
    }

    /// An agentless Linux device named `name` (not prefixed: groups are the test's own) at a
    /// documentation address, in the group `group` of [`LOCAL_DEVICES`]; answers its id.
    pub async fn local_device(&mut self, group: &str, name: &str) -> String {
        self.local_device_of(group, name, LINUX).await
    }

    /// An agentless device named `name` in the group `group` of [`LOCAL_DEVICES`], added as one
    /// of the agent type `os` ([`WINDOWS`], [`LINUX`] or [`MACOS`], the only ones MeshCentral
    /// takes for a local device); answers its id, such as `node//…`.
    pub async fn local_device_of(&mut self, group: &str, name: &str, os: u64) -> String {
        command(
            &mut self.admin,
            json!({"action": "addlocaldevice", "meshid": group, "devicename": name,
                   "hostname": "192.0.2.20", "type": os}),
        )
        .await;
        // MeshCentral does not answer the new device's id: it is the one of that name in the
        // group.
        let listed = command(&mut self.admin, json!({"action": "nodes", "meshid": group})).await;
        let ids: Vec<&str> = listed["nodes"]
            .as_object()
            .into_iter()
            .flat_map(|groups| groups.values())
            .flat_map(|nodes| nodes.as_array().into_iter().flatten())
            .filter(|node| node["name"] == name)
            .filter_map(|node| node["_id"].as_str())
            .collect();
        assert_eq!(ids.len(), 1, "one device {name} in {group}: {listed}");
        ids[0].to_owned()
    }

    /// Moves the device `node` to the group `group`, of the same type as its own.
    pub async fn move_device(&mut self, node: &str, group: &str) {
        command(
            &mut self.admin,
            json!({"action": "changeDeviceMesh", "nodeids": [node], "meshid": group}),
        )
        .await;
    }

    /// Removes the device `node` from MeshCentral.
    pub async fn remove_device(&mut self, node: &str) {
        command(
            &mut self.admin,
            json!({"action": "removedevices", "nodeids": [node]}),
        )
        .await;
    }

    /// Renames the group `group` to `name` after the prefix.
    pub async fn rename(&mut self, group: &str, name: &str) {
        let meshname = self.name(name);
        command(
            &mut self.admin,
            json!({"action": "editmesh", "meshid": group, "meshname": meshname}),
        )
        .await;
    }

    /// Removes the add-on's account's link to the group `group`, which it no longer sees.
    pub async fn unlink(&mut self, group: &str) {
        let user = self.user_id();
        command(
            &mut self.admin,
            json!({"action": "removemeshuser", "meshid": group, "userid": user}),
        )
        .await;
    }

    /// Deletes the test's group `group`, its devices with it.
    pub async fn delete_group(&mut self, group: &str) {
        command(
            &mut self.admin,
            json!({"action": "deletemesh", "meshid": group}),
        )
        .await;
        self.groups.retain(|g| g != group);
    }

    /// The device shares of the device `node`, as its administrator lists them, links included.
    pub async fn device_shares(&mut self, node: &str) -> Vec<Value> {
        let listed = command(
            &mut self.admin,
            json!({"action": "deviceShares", "nodeid": node}),
        )
        .await;
        listed["deviceShares"]
            .as_array()
            .unwrap_or_else(|| panic!("the shares of {node}: {listed}"))
            .clone()
    }

    /// Removes the test's groups, their devices with them, and its account.
    pub async fn clean_up(mut self) {
        for group in self.groups.clone() {
            self.delete_group(&group).await;
        }
        let user = self.user_id();
        command(
            &mut self.admin,
            json!({"action": "deleteuser", "userid": user}),
        )
        .await;
        self.admin.close().await;
    }
}
