//! The warning about a database on another host reached without verify-full is logged by the
//! server at every start, not by a one-off command, and the log goes to standard error, so that
//! what a command prints, such as an add-on's token, is all its output holds.

#[allow(dead_code, reason = "not every helper is used here")]
mod common;

use std::io::{BufRead, BufReader};
use std::net::ToSocketAddrs;
use std::process::{Command, Stdio};

use common::{OwnDatabase, dir, hd};

const WARNING: &str = "the database is not on this machine";

/// The test database's connection string under a host name that is not this machine's, dialled
/// at the test server's address, without TLS: the core takes the database to be elsewhere.
fn elsewhere(database: &OwnDatabase) -> String {
    let mut url = url::Url::parse(&database.url()).unwrap();
    let port = url.port().unwrap_or(5432);
    let address = (url.host_str().unwrap(), port)
        .to_socket_addrs()
        .unwrap()
        .next()
        .unwrap()
        .ip();
    url.set_host(Some("db.test")).unwrap();
    url.query_pairs_mut()
        .append_pair("hostaddr", &address.to_string())
        .append_pair("sslmode", "disable");
    url.into()
}

#[test]
fn a_one_off_command_does_not_warn_and_logs_to_standard_error() {
    let database = OwnDatabase::create("warning_command");
    let url = elsewhere(&database);
    let dir = dir();

    let migrated = hd(&dir, &["migrate"], &[("HD_DATABASE_URL", &url)]);

    std::fs::remove_dir_all(dir).unwrap();
    let log = String::from_utf8_lossy(&migrated.stderr);
    assert!(migrated.status.success(), "{log}");
    assert!(
        log.contains("PostgreSQL"),
        "no log on standard error: {log}"
    );
    assert!(!log.contains(WARNING), "{log}");
    assert!(
        migrated.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&migrated.stdout)
    );
}

#[test]
fn the_server_warns_at_its_start() {
    let database = OwnDatabase::create("warning_serve");
    let url = elsewhere(&database);
    let dir = dir();

    let mut command = Command::new(env!("CARGO_BIN_EXE_hd"));
    command.arg("serve").current_dir(&dir).env_clear();
    for name in ["PATH", "SystemRoot", "SYSTEMROOT", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut server = command
        .env("HD_DATABASE_URL", &url)
        .env("HD_LISTEN", "127.0.0.1:0")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Up to the line that says it serves, or to its end if it stops first.
    let mut log = Vec::new();
    for line in BufReader::new(server.stderr.take().unwrap()).lines() {
        let line = line.unwrap();
        let serving = line.contains("serving the HTTP API");
        log.push(line);
        if serving {
            break;
        }
    }
    server.kill().unwrap();
    server.wait().unwrap();

    std::fs::remove_dir_all(dir).unwrap();
    let log = log.join("\n");
    assert!(log.contains("serving the HTTP API"), "{log}");
    assert!(
        log.lines()
            .any(|line| line.contains(WARNING) && line.contains("sslmode disable")),
        "{log}"
    );
}
