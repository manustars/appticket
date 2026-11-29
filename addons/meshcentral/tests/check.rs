//! The `check` command against the MeshCentral in a container and the real core, run as an
//! install runs it: it says whether the add-on gets in, which device groups its account sees and
//! who covers each of their names. Ignored by default, since it needs MeshCentral
//! (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server
//! (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs it.

mod common;

use std::path::Path;
use std::process::Command;

use common::{AGENT_DEVICES, Core, LOCAL_DEVICES, TestMeshCentral, ca_file, meshcentral_url};
use uuid::Uuid;

/// Runs `hd-meshcentral check` in `dir`, with only the configuration file naming `url` and the
/// four secrets. Answers what it printed, or its error.
fn check(dir: &Path, core: &Core, mc: &TestMeshCentral, url: &str) -> Result<String, String> {
    let config = format!(
        "[core]\nurl = {:?}\n\n[assets]\ndefault_kind = \"Desktop\"\n\n[meshcentral]\n\
         url = {url:?}\npublic_url = {url:?}\nca_file = {:?}\ntimeout_seconds = 10\n",
        core.url,
        ca_file().to_str().unwrap(),
    );
    std::fs::write(dir.join("meshcentral.toml"), config).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_hd-meshcentral"));
    command.arg("check").current_dir(dir).env_clear();
    for name in ["PATH", "SystemRoot", "SYSTEMROOT", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let output = command
        .env("HD_MESHCENTRAL_CONFIG", dir.join("meshcentral.toml"))
        .env("HD_MESHCENTRAL_TOKEN", &core.token)
        .env("HD_MESHCENTRAL_LOGIN_TOKEN_USER", &mc.login.user)
        .env("HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD", &mc.login.password)
        .env("HD_MESHCENTRAL_EVENT_SECRET", &core.event_secret)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(stderr)
    }
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn check_reports_the_connection_and_the_groups_covered_or_not() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    mc.group("Brightfield offices", LOCAL_DEVICES).await;
    mc.group("Lab", AGENT_DEVICES).await;
    mc.group("Shared", LOCAL_DEVICES).await;
    mc.group("SHARED", LOCAL_DEVICES).await;
    let brightfield = core.customer("Brightfield").await;
    let harbor = core.customer("Harbor Lane").await;
    // check writes nothing: the name list comes from a round, before agents can pick from it.
    hd_meshcentral::sync::Syncer::new(
        core.addon(),
        mc.meshcentral(),
        common::SYSTEM,
        common::any_kind(),
    )
    .run()
    .await
    .unwrap();
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    // The list spells the shared name as the first of its groups in name order.
    core.reference(harbor, &mc.name("SHARED")).await;
    let dir = std::env::temp_dir().join(format!("hd-meshcentral-check-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    let printed = check(&dir, &core, &mc, &meshcentral_url()).unwrap();
    let url = format!("{}/", meshcentral_url().trim_end_matches('/'));
    assert_eq!(
        printed,
        format!(
            "The add-on gets into MeshCentral at {url} as {account}.\n\
             Its account sees 4 device groups, listed as 3 names of the system MeshCentral:\n\
             - \"{offices}\": covered by Brightfield.\n\
             - \"{lab}\": not covered: no customer has it.\n\
             - \"{shared}\", the name of 2 device groups: covered by Harbor Lane; their devices \
             are conflicts, neither imported nor updated, until the groups have different \
             names.\n",
            account = mc.account,
            offices = mc.name("Brightfield offices"),
            lab = mc.name("Lab"),
            shared = mc.name("SHARED"),
        )
    );

    // Nothing answers there: check says it does not get in (and no login is tried).
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let refused = check(&dir, &core, &mc, &format!("https://127.0.0.1:{port}/")).unwrap_err();
    assert!(
        refused.contains(&format!(
            "the add-on does not get into MeshCentral at https://127.0.0.1:{port}/"
        )),
        "{refused}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    mc.clean_up().await;
}
