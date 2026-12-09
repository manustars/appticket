//! The asset state of each asset in the asset list, from the bulk read of every add-on's asset
//! states, kept 30 seconds in memory and never stored (ADR 0015), and the number of assets with a
//! problem within the agent's customer access (ADR 0012).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, Logs, agent_with};
use crate::testing::{self, Answer, addon_at, fake_bulk_addon, serve, supplied_asset};

/// What the list says of the asset called `name`: its asset state and each add-on's entry.
fn listed<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not in the list: {list}"))
}

/// An add-on that offers the bulk read gives each of its assets in the list its state, its
/// summary in each language it wrote it in and the views of remote access it offers, from one
/// read signed as live details are over `GET /assets`; an asset of its that it leaves out of its
/// answer has no answer from it, and an asset no add-on supplies or is linked to has no state.
/// One asset read by its id says the same. Neither ever asks for an asset's live details.
#[sqlx::test]
async fn an_addon_s_bulk_read_gives_its_assets_their_state_and_summary_in_the_list(db: PgPool) {
    let api = Client::new(&db).await;
    let (url, bulk_asked, live_details_asked) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [
            {"reference": "host-1", "state": "problem",
             "summary": {"en": "2 problems, severity High", "it": "2 problemi, gravità Alta"},
             "remote_access": {"views": ["terminal", "desktop", "printer"], "online": true}},
            {"reference": "host-2", "state": "ok", "summary": "online for 3 days"},
            {"reference": "host-of-another-help-desk", "state": "warning"}
        ]}))
    })
    .await;
    let watchtower = addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-2").await;
    supplied_asset(&db, brightfield, "SRV-03", "watchtower", "host-3").await;
    testing::asset(&db, brightfield, "Laptop", "LT-01").await;

    let list = api.get("/api/assets").await;
    assert_eq!(
        listed(&list, "SRV-01")["state_by_addon"],
        json!([{
            "addon": "watchtower", "addon_display_name": null,
            "state": "problem",
            "summary": {"en": "2 problems, severity High", "it": "2 problemi, gravità Alta"},
            "remote_access": {"views": ["desktop", "terminal"], "online": true}
        }])
    );
    assert_eq!(listed(&list, "SRV-01")["state"], "problem");
    assert_eq!(
        listed(&list, "SRV-02")["state_by_addon"],
        json!([{"addon": "watchtower", "addon_display_name": null, "state": "ok",
                "summary": {"en": "online for 3 days"}}]),
        "a single string is the summary in English"
    );
    assert_eq!(listed(&list, "SRV-02")["state"], "ok");
    assert_eq!(
        listed(&list, "SRV-03")["state_by_addon"],
        json!([{"addon": "watchtower", "addon_display_name": null, "state": "no_answer"}]),
        "left out of the add-on's answer"
    );
    assert_eq!(listed(&list, "SRV-03")["state"], "no_answer");
    assert_eq!(listed(&list, "LT-01")["state_by_addon"], json!([]));
    assert_eq!(listed(&list, "LT-01")["state"], Value::Null);
    assert_eq!(
        &api.get(&format!("/api/assets/{srv}")).await,
        listed(&list, "SRV-01"),
        "one asset says what the list says, from the same read"
    );

    let bulk_asked = bulk_asked.lock().unwrap();
    assert_eq!(bulk_asked.len(), 1, "one read for all its assets");
    let headers = &bulk_asked[0];
    let timestamp: u64 = headers[crate::addons::HEADER_TIMESTAMP]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        headers[crate::addons::HEADER_SIGNATURE].to_str().unwrap(),
        crate::addons::signature(&watchtower.event_secret, timestamp, b"GET /assets")
    );
    assert!(
        live_details_asked.lock().unwrap().is_empty(),
        "the list never asks assets one at a time"
    );
}

/// An add-on that answers the bulk read with 404, as one that does not offer it does, with
/// another status or with something that breaks the contract gives its assets no entry, and the
/// log says why and what to do; a switched-off add-on is not asked and gives none either. Another
/// add-on's entry for the same asset is not affected.
#[sqlx::test]
async fn an_addon_that_does_not_offer_the_bulk_read_or_breaks_its_contract_gives_no_entry(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut asked = Vec::new();
    for (addon, answer) in [
        ("inventory", Answer::Status(StatusCode::NOT_FOUND)),
        (
            "printers",
            Answer::Status(StatusCode::INTERNAL_SERVER_ERROR),
        ),
        (
            "alarms",
            Answer::Json(json!({"assets": [{"reference": "a-1", "state": "fine"}]})),
        ),
        ("ledger", Answer::Garbage),
        (
            "records",
            Answer::Json(json!({"assets": [], "padding": "x".repeat(4 * 1024 * 1024)})),
        ),
        (
            "backups",
            Answer::Json(json!({"assets": [{"reference": "a-1", "state": "ok"}]})),
        ),
    ] {
        let (url, bulk_asked, _) = fake_bulk_addon(move || answer.clone()).await;
        addon_at(&db, addon, &url).await;
        supplied_asset(&db, brightfield, &format!("SRV-{addon}"), addon, "a-1").await;
        asked.push((addon, bulk_asked));
    }
    crate::addons::set_enabled(&db, "backups", false)
        .await
        .unwrap();
    // Watchtower is linked to inventory's server, and answers for it.
    let (url, _, _) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [{"reference": "w-1", "state": "warning"}]}))
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let inventory_s = crate::catalog::assets_of(&db, brightfield)
        .await
        .unwrap()
        .into_iter()
        .find(|asset| asset.name == "SRV-inventory")
        .unwrap()
        .id;
    testing::link_addon(&db, inventory_s, "watchtower", "w-1").await;

    let logs = Logs::default();
    let list = {
        let _capture = logs.capture();
        api.get("/api/assets").await
    };
    for addon in ["printers", "alarms", "ledger", "records", "backups"] {
        let asset = listed(&list, &format!("SRV-{addon}"));
        assert_eq!(asset["state_by_addon"], json!([]), "{addon}");
        assert_eq!(asset["state"], Value::Null, "{addon}");
    }
    assert_eq!(
        listed(&list, "SRV-inventory")["state_by_addon"],
        json!([{"addon": "watchtower", "addon_display_name": null, "state": "warning"}]),
    );
    assert_eq!(listed(&list, "SRV-inventory")["state"], "warning");
    for (addon, bulk_asked) in &asked {
        let expected = usize::from(*addon != "backups");
        assert_eq!(bulk_asked.lock().unwrap().len(), expected, "{addon}");
    }

    let logs = logs.text();
    let line = |addon: &str| -> String {
        logs.lines()
            .find(|line| line.contains(&format!("addon={addon}")))
            .unwrap_or_else(|| panic!("nothing logged of {addon}: {logs}"))
            .to_owned()
    };
    assert!(line("inventory").contains("does not offer the bulk read of asset states"));
    assert!(line("inventory").contains("sdk/README.md"));
    assert!(line("printers").contains("500"));
    assert!(line("alarms").contains("breaks the contract"));
    assert!(line("alarms").contains("unknown variant"));
    assert!(line("ledger").contains("breaks the contract"));
    assert!(line("records").contains("larger than 4194304 bytes"));
    assert!(
        !logs.contains("addon=backups"),
        "a switched-off add-on is not asked"
    );
}

/// An add-on built on the Rust SDK serves the core's bulk read: the SDK's router checks the core's
/// signature with the event secret, and the states, summaries in each language, the longest
/// included, and remote access its handler gives reach the asset list and the problem count. One
/// built on the SDK that serves its live details alone answers 404, which gives its assets no
/// state from it, and its live details are read as before.
#[sqlx::test]
async fn an_addon_built_on_the_sdk_serves_the_bulk_read(db: PgPool) {
    use hd_addon_sdk::asset_states::Entry;
    use hd_addon_sdk::live_details::{DetailState, Label, LiveDetails, in_english};
    use hd_addon_sdk::remote_access::{RemoteAccess, View};
    let api = Client::new(&db).await;
    let longest = "à".repeat(200);
    let watchtower = addon_at(&db, "watchtower", "http://127.0.0.1:9").await;
    let verifier = hd_addon_sdk::Verifier::new(watchtower.event_secret);
    let addon = hd_addon_sdk::server::live_details_router(verifier.clone(), |_| async {
        Ok(None::<LiveDetails>)
    })
    .merge(hd_addon_sdk::server::asset_states_router(verifier, {
        let longest = longest.clone();
        move || {
            let longest = longest.clone();
            async move {
                Ok(vec![
                    Entry {
                        reference: "host-1".into(),
                        state: DetailState::Problem,
                        summary: Some(Label::from([
                            ("en".to_owned(), "2 problems, severity High".to_owned()),
                            ("it".to_owned(), "2 problemi, gravità Alta".to_owned()),
                        ])),
                        remote_access: Some(RemoteAccess {
                            views: vec![View::Terminal, View::Desktop],
                            online: true,
                        }),
                    },
                    Entry {
                        reference: "host-2".into(),
                        state: DetailState::Ok,
                        summary: Some(in_english(longest)),
                        remote_access: None,
                    },
                ])
            }
        }
    }));
    crate::addons::set_url(&db, "watchtower", &serve(addon).await)
        .await
        .unwrap();
    let inventory = addon_at(&db, "inventory", "http://127.0.0.1:9").await;
    let inventory = hd_addon_sdk::server::live_details_router(
        hd_addon_sdk::Verifier::new(inventory.event_secret),
        |_| async {
            Ok(Some(LiveDetails {
                state: DetailState::Warning,
                fields: vec![],
                links: vec![],
            }))
        },
    );
    crate::addons::set_url(&db, "inventory", &serve(inventory).await)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-2").await;
    let printer = supplied_asset(&db, brightfield, "PRN-01", "inventory", "printer-3").await;

    let logs = Logs::default();
    let list = {
        let _capture = logs.capture();
        api.get("/api/assets").await
    };
    assert_eq!(
        listed(&list, "SRV-01")["state_by_addon"],
        json!([{
            "addon": "watchtower", "addon_display_name": null,
            "state": "problem",
            "summary": {"en": "2 problems, severity High", "it": "2 problemi, gravità Alta"},
            "remote_access": {"views": ["desktop", "terminal"], "online": true}
        }])
    );
    assert_eq!(
        listed(&list, "SRV-02")["state_by_addon"],
        json!([{"addon": "watchtower", "addon_display_name": null, "state": "ok",
                "summary": {"en": longest}}])
    );
    assert_eq!(listed(&list, "PRN-01")["state_by_addon"], json!([]));
    assert_eq!(listed(&list, "PRN-01")["state"], Value::Null);
    let logs = logs.text();
    assert!(
        logs.lines().any(|line| line.contains("addon=inventory")
            && line.contains("does not offer the bulk read of asset states")),
        "{logs}"
    );
    assert_eq!(
        api.get("/api/assets/problem-count").await,
        json!({"problems": 1})
    );
    let details = api
        .get(&format!("/api/customers/{brightfield}/assets/live-details"))
        .await;
    let printer_s = details
        .as_array()
        .unwrap()
        .iter()
        .find(|details| details["asset_id"] == json!(printer))
        .unwrap_or_else(|| panic!("no live details of the printer: {details}"));
    assert_eq!(printer_s["details"]["state"], "warning", "{details}");
}

/// The core waits 5 seconds for an add-on's bulk read: an answer after 2 seconds is shown, one
/// after 9 seconds, like an add-on nothing answers for, is no answer for its assets, and the list
/// comes without waiting for it, nor asking any asset's live details. That no answer is kept as an
/// answer is: the next list within 30 seconds does not wait for the add-on again.
#[sqlx::test]
async fn an_addon_that_does_not_answer_within_five_seconds_shows_as_no_answer(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (in_time, in_time_asked, in_time_live) = fake_bulk_addon(|| {
        Answer::Late(
            Duration::from_secs(2),
            json!({"assets": [{"reference": "w-1", "state": "ok"}]}),
        )
    })
    .await;
    addon_at(&db, "watchtower", &in_time).await;
    let (too_late, too_late_asked, too_late_live) = fake_bulk_addon(|| {
        Answer::Late(
            Duration::from_secs(9),
            json!({"assets": [{"reference": "i-1", "state": "ok"}]}),
        )
    })
    .await;
    addon_at(&db, "inventory", &too_late).await;
    // Nothing listens where this add-on is.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let down = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    addon_at(&db, "printers", &down).await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "w-1").await;
    supplied_asset(&db, brightfield, "PC-01", "inventory", "i-1").await;
    supplied_asset(&db, brightfield, "PRN-01", "printers", "p-1").await;

    let started = Instant::now();
    let list = api.get("/api/assets").await;
    let took = started.elapsed();
    // The 5 seconds and some room for a busy machine, well before the late add-on's 9.
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(8),
        "took {took:?}"
    );
    assert_eq!(listed(&list, "SRV-01")["state"], "ok");
    for name in ["PC-01", "PRN-01"] {
        assert_eq!(listed(&list, name)["state"], "no_answer", "{name}");
    }
    assert_eq!(
        listed(&list, "PC-01")["state_by_addon"],
        json!([{"addon": "inventory", "addon_display_name": null, "state": "no_answer"}])
    );
    for live_details in [in_time_live, too_late_live] {
        assert!(
            live_details.lock().unwrap().is_empty(),
            "the list never asks assets one at a time"
        );
    }

    // Well within the 5 seconds a new read of the late add-on would wait, even on a busy machine.
    let started = Instant::now();
    let again = api.get("/api/assets").await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(again, list);
    assert_eq!(in_time_asked.lock().unwrap().len(), 1);
    assert_eq!(too_late_asked.lock().unwrap().len(), 1);
}

/// Agents asking while an add-on's bulk read is under way wait for that read and share it: lists
/// and problem counts asked at once, by two agents, make one read of each add-on.
#[sqlx::test]
async fn concurrent_requests_share_one_read_in_flight(db: PgPool) {
    let api = Client::new(&db).await;
    let state = api.state.clone();
    let other = agent_with(
        &db,
        "rita@northgate.test",
        &[],
        &crate::customer_access::CustomerAccess::All,
    )
    .await
    .in_state(state);
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (url, bulk_asked, _) = fake_bulk_addon(|| {
        Answer::Late(
            Duration::from_millis(300),
            json!({"assets": [{"reference": "w-1", "state": "problem"}]}),
        )
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "w-1").await;

    let lists = futures_util::future::join_all(
        [&api, &other, &api]
            .into_iter()
            .map(|agent| agent.get("/api/assets")),
    );
    let counts = futures_util::future::join_all(
        [&other, &api]
            .into_iter()
            .map(|agent| agent.get("/api/assets/problem-count")),
    );
    let (lists, counts) = tokio::join!(lists, counts);
    for list in lists {
        assert_eq!(listed(&list, "SRV-01")["state"], "problem");
    }
    for count in counts {
        assert_eq!(count, json!({"problems": 1}));
    }
    assert_eq!(bulk_asked.lock().unwrap().len(), 1);
}

/// The core's clock moves only when the test says, so that the 30 seconds are measured exactly.
fn on_a_test_clock(api: &Client) -> crate::http::AppState {
    crate::http::AppState {
        clock: crate::clock::Clock::test(),
        ..api.state.clone()
    }
}

/// An add-on's answer is kept 30 seconds in memory, shared by every agent: 29 seconds on the
/// add-on is not asked again, whatever it would say now; 30 seconds on, it is. The time passes on
/// the core's clock, without waiting.
#[sqlx::test]
async fn an_answer_is_kept_thirty_seconds_then_the_addon_is_asked_again(db: PgPool) {
    let api = Client::new(&db).await;
    let state = on_a_test_clock(&api);
    let api = api.in_state(state.clone());
    let other = agent_with(
        &db,
        "rita@northgate.test",
        &[],
        &crate::customer_access::CustomerAccess::All,
    )
    .await
    .in_state(state.clone());
    let brightfield = testing::customer(&db, "Brightfield").await;
    let says = Arc::new(Mutex::new("ok"));
    let (url, bulk_asked, _) = fake_bulk_addon({
        let says = says.clone();
        move || {
            let state = *says.lock().unwrap();
            Answer::Json(json!({"assets": [{"reference": "w-1", "state": state}]}))
        }
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "w-1").await;

    assert_eq!(server_state(&api).await, "ok");
    *says.lock().unwrap() = "problem";
    state.clock.advance(Duration::from_secs(29));
    assert_eq!(server_state(&other).await, "ok", "29 seconds on");
    assert_eq!(bulk_asked.lock().unwrap().len(), 1);

    state.clock.advance(Duration::from_secs(1));
    assert_eq!(server_state(&other).await, "problem", "30 seconds on");
    assert_eq!(server_state(&api).await, "problem");
    assert_eq!(bulk_asked.lock().unwrap().len(), 2);
}

/// A kept answer whose time is ahead of the core's clock, as when the system's clock is set back,
/// is not kept on for as long as the clock went back: the add-on is asked again.
#[sqlx::test]
async fn an_answer_is_not_kept_when_the_clock_goes_back(db: PgPool) {
    let api = Client::new(&db).await;
    let state = on_a_test_clock(&api);
    let api = api.in_state(state.clone());
    let brightfield = testing::customer(&db, "Brightfield").await;
    let says = Arc::new(Mutex::new("ok"));
    let (url, bulk_asked, _) = fake_bulk_addon({
        let says = says.clone();
        move || {
            let state = *says.lock().unwrap();
            Answer::Json(json!({"assets": [{"reference": "w-1", "state": state}]}))
        }
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "w-1").await;

    assert_eq!(server_state(&api).await, "ok");
    *says.lock().unwrap() = "problem";
    state.clock.set_back(Duration::from_secs(60 * 60));
    assert_eq!(server_state(&api).await, "problem");
    assert_eq!(bulk_asked.lock().unwrap().len(), 2);
}

/// The asset state of SRV-01, the only asset, as `agent` reads it in the list.
async fn server_state(agent: &Client) -> Value {
    listed(&agent.get("/api/assets").await, "SRV-01")["state"].clone()
}

/// Nothing about states is stored: another core on the same database, whose memory holds no
/// answer, asks the add-on again and shows what it says now, while the first still shows what it
/// kept.
#[sqlx::test]
async fn nothing_about_states_is_stored_another_core_asks_again(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let offers = Arc::new(Mutex::new(true));
    let (url, bulk_asked, _) = fake_bulk_addon({
        let offers = offers.clone();
        move || {
            if *offers.lock().unwrap() {
                Answer::Json(json!({"assets": [{"reference": "w-1", "state": "problem"}]}))
            } else {
                Answer::Status(StatusCode::NOT_FOUND)
            }
        }
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    supplied_asset(&db, brightfield, "SRV-01", "watchtower", "w-1").await;

    assert_eq!(server_state(&api).await, "problem");
    *offers.lock().unwrap() = false;
    let first_core = api.state.clone();
    let another_core = api.in_state(crate::http::AppState::for_tests(&db));
    assert_eq!(server_state(&another_core).await, Value::Null);
    let api = another_core.in_state(first_core);
    assert_eq!(server_state(&api).await, "problem", "kept in memory");
    assert_eq!(bulk_asked.lock().unwrap().len(), 2);
}

/// An asset's state is the worst its add-ons give it: problem before warning, no answer and ok,
/// with each add-on's entry, its source first and the linked add-ons by name; an asset that no
/// add-on supplies or is linked to has none.
#[sqlx::test]
async fn the_asset_state_is_the_worst_its_addons_give(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let answering = |states: Value| {
        let assets: Vec<Value> = states
            .as_object()
            .unwrap()
            .iter()
            .map(|(reference, state)| json!({"reference": reference, "state": state}))
            .collect();
        move || Answer::Json(json!({ "assets": assets }))
    };
    let (url, _, _) = fake_bulk_addon(answering(json!({
        "w-a": "ok", "w-b": "problem", "w-c": "ok", "w-d": "ok", "w-f": "warning", "w-g": "ok"
    })))
    .await;
    addon_at(&db, "watchtower", &url).await;
    // Says nothing of B, C and F.
    let (url, _, _) = fake_bulk_addon(answering(json!({"i-a": "warning", "i-g": "problem"}))).await;
    addon_at(&db, "inventory", &url).await;
    let (url, _, _) = fake_bulk_addon(answering(json!({"l-a": "ok"}))).await;
    addon_at(&db, "alarms", &url).await;
    for asset in ["a", "b", "c", "d", "f", "g"] {
        let id = supplied_asset(
            &db,
            brightfield,
            &format!("SRV-{asset}"),
            "watchtower",
            &format!("w-{asset}"),
        )
        .await;
        if asset != "d" {
            testing::link_addon(&db, id, "inventory", &format!("i-{asset}")).await;
        }
        if asset == "a" {
            testing::link_addon(&db, id, "alarms", "l-a").await;
        }
    }
    testing::asset(&db, brightfield, "Laptop", "LT-e").await;

    let list = api.get("/api/assets").await;
    let states: Vec<(&str, &Value)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|asset| (asset["name"].as_str().unwrap(), &asset["state"]))
        .collect();
    assert_eq!(
        states,
        [
            ("LT-e", &Value::Null),
            ("SRV-a", &json!("warning")),
            ("SRV-b", &json!("problem")),
            ("SRV-c", &json!("no_answer")),
            ("SRV-d", &json!("ok")),
            ("SRV-f", &json!("warning")),
            ("SRV-g", &json!("problem")),
        ]
    );
    assert_eq!(
        listed(&list, "SRV-a")["state_by_addon"],
        json!([
            {"addon": "watchtower", "addon_display_name": null, "state": "ok"},
            {"addon": "alarms", "addon_display_name": null, "state": "ok"},
            {"addon": "inventory", "addon_display_name": null, "state": "warning"}
        ])
    );
    assert_eq!(
        listed(&list, "SRV-b")["state_by_addon"],
        json!([
            {"addon": "watchtower", "addon_display_name": null, "state": "problem"},
            {"addon": "inventory", "addon_display_name": null, "state": "no_answer"}
        ])
    );
}

/// The number of assets with a problem counts only the active assets of the customers within the
/// agent's customer access: an agent limited to Brightfield counts Brightfield's one, not
/// Oakmont's, and its read does not even ask an add-on that only supplies Oakmont; the list agrees
/// with the count.
#[sqlx::test]
async fn the_problem_count_covers_only_assets_within_the_agent_s_access(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let limited = agent_with(
        &db,
        "rita@northgate.test",
        &[],
        &crate::customer_access::CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let (url, _, _) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [
            {"reference": "bf-1", "state": "problem"},
            {"reference": "bf-2", "state": "warning"},
            {"reference": "bf-3", "state": "problem"},
            {"reference": "om-1", "state": "problem"},
            {"reference": "om-2", "state": "problem"}
        ]}))
    })
    .await;
    let watchtower = addon_at(&db, "watchtower", &url).await;
    let (url, lantern_asked, _) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [{"reference": "om-3", "state": "problem"}]}))
    })
    .await;
    addon_at(&db, "lantern", &url).await;
    supplied_asset(&db, brightfield, "SRV-BF-1", "watchtower", "bf-1").await;
    supplied_asset(&db, brightfield, "SRV-BF-2", "watchtower", "bf-2").await;
    let retired = supplied_asset(&db, brightfield, "SRV-BF-3", "watchtower", "bf-3").await;
    // Retired by its source, which no longer sees it.
    let (status, body) = Client::new_with_token(&db, &watchtower.token, api.agent)
        .call("POST", &format!("/api/addon/assets/{retired}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    supplied_asset(&db, oakmont, "SRV-OM-1", "watchtower", "om-1").await;
    supplied_asset(&db, oakmont, "SRV-OM-2", "watchtower", "om-2").await;
    supplied_asset(&db, oakmont, "SRV-OM-3", "lantern", "om-3").await;

    let problems_in = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .filter(|asset| asset["state"] == "problem")
            .map(|asset| asset["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        limited.get("/api/assets/problem-count").await,
        json!({"problems": 1})
    );
    assert_eq!(problems_in(&limited.get("/api/assets").await), ["SRV-BF-1"]);
    assert!(
        lantern_asked.lock().unwrap().is_empty(),
        "an add-on of Oakmont's assets alone is not asked"
    );
    assert_eq!(
        api.get("/api/assets/problem-count").await,
        json!({"problems": 4})
    );
    assert_eq!(
        problems_in(&api.get("/api/assets").await),
        ["SRV-BF-1", "SRV-OM-1", "SRV-OM-2", "SRV-OM-3"]
    );
}

/// The specification describes the bulk read the core makes of an add-on, as a webhook beside
/// live details: `GET <url>/assets`, signed, answered with each asset's reference, state, summary
/// and remote access; and the problem count agents read.
#[test]
fn the_specification_describes_the_bulk_read_an_addon_serves() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let operation = &spec["webhooks"]["asset_states"]["get"];
    let parameters: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["hd-timestamp", "hd-signature"]);
    let schema = |reference: &Value| -> Value {
        let name = reference.as_str().unwrap().rsplit('/').next().unwrap();
        spec["components"]["schemas"][name].clone()
    };
    let properties = |schema: &Value| -> Vec<String> {
        let mut names: Vec<String> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    };
    let answer =
        schema(&operation["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]);
    assert_eq!(properties(&answer), ["assets"]);
    let asset = schema(&answer["properties"]["assets"]["items"]["$ref"]);
    assert_eq!(
        properties(&asset),
        ["reference", "remote_access", "state", "summary"]
    );
    assert!(spec["paths"]["/api/assets/problem-count"]["get"].is_object());
}
