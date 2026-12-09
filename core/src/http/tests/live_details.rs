//! The live details of assets, as agents read them beside a customer's assets and a ticket's.

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, Logs, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing::{
    self, Answer, addon_at, fake_addon, link_addon, live_details_answer, supplied_asset,
};

/// Beside a customer's assets agents read the live details of each from its source, with every
/// label in each language the add-on gave; a hand-made asset has none.
#[sqlx::test]
async fn agents_read_the_live_details_of_a_customer_s_assets(db: PgPool) {
    let api = Client::new(&db).await;
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset(&db, brightfield, "Laptop", "PC-0001").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

    let details = api
        .get(&format!("/api/customers/{brightfield}/assets/live-details"))
        .await;
    assert_eq!(
        details,
        json!([{
            "asset_id": srv,
            "addon": "watchtower", "addon_display_name": null,
            "details": {
                "state": "warning",
                "fields": [
                    {"label": {"en": "Disk /var", "it": "Disco /var"},
                     "value": {"en": "91% full"}},
                    {"label": {"en": "Uptime"}, "value": {"en": "12 days"}}
                ],
                "links": [{"label": {"en": "Open in Watchtower"},
                           "url": "https://watchtower.example.com/hosts/1042"}]
            }
        }])
    );

    let (status, _) = api
        .call(
            "GET",
            &format!(
                "/api/customers/{}/assets/live-details",
                uuid::Uuid::new_v4()
            ),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a customer that does not exist"
    );
}

/// On a ticket agents read the live details of the ticket's assets only. One add-on that answers
/// late leaves the others' details as they are and the page's request within time; a ticket that
/// does not exist is not found.
#[sqlx::test]
async fn a_ticket_s_assets_have_their_live_details_and_a_slow_addon_holds_nothing_up(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let number = testing::ticket(&db, brightfield, None, "<disk@brightfield.test>").await;
    for asset in [srv, pc] {
        let (status, body) = api
            .call(
                "PUT",
                &format!("/api/tickets/{number}/assets/{asset}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }

    let started = Instant::now();
    let details = api
        .get(&format!("/api/tickets/{number}/assets/live-details"))
        .await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    // In the order the ticket lists its assets: by kind, then name.
    assert_eq!(
        got,
        [
            (pc.to_string(), "inventory".to_owned(), false),
            (srv.to_string(), "watchtower".to_owned(), true),
        ]
    );
    // Each add-on was asked with its own reference, and only for the assets the ticket links.
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked
            .lock()
            .unwrap()
            .iter()
            .map(|(r, _)| r.clone())
            .collect()
    };
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let (status, _) = api
        .call("GET", "/api/tickets/999999/assets/live-details", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A ticket asks an add-on first for its assets with a problem, then those with a warning, then
/// the rest, each group in the ticket's order, by the asset states the core already holds from
/// the add-on's bulk read, however old, without reading them again: with 14 assets and an add-on
/// that answers only the first 8 reads before the 2-second deadline, the 3 with a problem and the
/// first 5 with a warning have their live details, though the ticket lists them after the others.
/// An asset the bulk read leaves out counts as the rest. The answer keeps the ticket's order. The
/// deadline passes on the core's clock, without waiting.
#[sqlx::test]
async fn a_ticket_reads_first_the_live_details_of_its_assets_with_a_problem(db: PgPool) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let api = Client::new(&db).await;
    let state = crate::http::AppState {
        clock: crate::clock::Clock::test(),
        ..api.state.clone()
    };
    let api = api.in_state(state.clone());
    let name = |n: usize| format!("SRV-{n:02}");
    // SRV-01 is left out of the bulk read; SRV-02 to SRV-04 are ok, SRV-05 to SRV-11 have a
    // warning and SRV-12 to SRV-14 a problem.
    let bulk: Vec<Value> = (2..=14)
        .map(|n| {
            let state = match n {
                12.. => "problem",
                5.. => "warning",
                _ => "ok",
            };
            json!({"reference": name(n), "state": state})
        })
        .collect();
    let bulk_reads = Arc::new(AtomicUsize::new(0));
    // The first 8 reads of live details are answered once all 8 have come; every later one is
    // held, and the test told of it.
    let arrived = Arc::new(AtomicUsize::new(0));
    let first = Arc::new(tokio::sync::Barrier::new(
        crate::live_details::READS_PER_ADDON,
    ));
    let (held_tx, mut held) = tokio::sync::mpsc::unbounded_channel::<String>();
    let app = axum::Router::new()
        .route(
            "/assets",
            axum::routing::get({
                let bulk_reads = bulk_reads.clone();
                move || {
                    bulk_reads.fetch_add(1, Ordering::SeqCst);
                    let bulk = bulk.clone();
                    async move { axum::Json(json!({ "assets": bulk })) }
                }
            }),
        )
        .route(
            "/assets/{reference}",
            axum::routing::get(
                move |axum::extract::Path(reference): axum::extract::Path<String>| {
                    let among_first = arrived.fetch_add(1, Ordering::SeqCst)
                        < crate::live_details::READS_PER_ADDON;
                    let (first, held_tx) = (first.clone(), held_tx.clone());
                    async move {
                        if among_first {
                            first.wait().await;
                            axum::Json(live_details_answer())
                        } else {
                            held_tx.send(reference).unwrap();
                            std::future::pending().await
                        }
                    }
                },
            ),
        );
    addon_at(&db, "watchtower", &testing::serve(app).await).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<racks@brightfield.test>").await;
    let mut assets = Vec::new();
    for n in 1..=14 {
        let asset = supplied_asset(&db, brightfield, &name(n), "watchtower", &name(n)).await;
        let (status, body) = api
            .call(
                "PUT",
                &format!("/api/tickets/{number}/assets/{asset}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assets.push(asset);
    }
    // The ticket's page reads its assets' states, then, a minute later, their live details: the
    // states read then are no longer kept for the list, but still say which to read first.
    let listed = api.get(&format!("/api/assets?ticket={number}")).await;
    assert_eq!(listed.as_array().unwrap().len(), 14);
    assert_eq!(bulk_reads.load(Ordering::SeqCst), 1);
    state.clock.advance(Duration::from_secs(60));

    let path = format!("/api/tickets/{number}/assets/live-details");
    let started = Instant::now();
    let (details, ()) = tokio::join!(api.get(&path), async {
        let mut not_answered = Vec::new();
        while not_answered.len() < 6 {
            not_answered.push(held.recv().await.unwrap());
        }
        not_answered.sort();
        assert_eq!(
            not_answered,
            ["SRV-01", "SRV-02", "SRV-03", "SRV-04", "SRV-10", "SRV-11"]
        );
        state.clock.advance(crate::live_details::TIMEOUT);
    });
    assert!(
        started.elapsed() < crate::live_details::TIMEOUT,
        "the deadline passed on the core's clock"
    );
    let got: Vec<(String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    let expected: Vec<(String, bool)> = assets
        .iter()
        .enumerate()
        .map(|(i, asset)| (asset.to_string(), matches!(i + 1, 5..=9 | 12..)))
        .collect();
    assert_eq!(got, expected, "in the ticket's order, by name");
    assert_eq!(
        bulk_reads.load(Ordering::SeqCst),
        1,
        "the live details read no states"
    );
}

/// On an asset's page agents read the live details of that asset alone: from its source, then the
/// add-ons linked to it, one that does not answer in time unavailable, and no other asset's add-on
/// asked. An asset of a customer outside the agent's access is not found before any add-on is
/// asked, as one that does not exist; a retired asset's add-ons are not asked, and it has none.
#[sqlx::test]
async fn an_asset_s_page_reads_the_live_details_of_that_asset_alone(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    link_addon(&db, srv, "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let depot = supplied_asset(&db, oakmont, "SRV-OM", "watchtower", "host-om").await;
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked.lock().unwrap().drain(..).map(|(r, _)| r).collect()
    };

    let started = Instant::now();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (srv.to_string(), "watchtower".to_owned(), true),
            (srv.to_string(), "inventory".to_owned(), false),
        ]
    );
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let (status, outside) = limited
        .call("GET", &format!("/api/assets/{depot}/live-details"), None)
        .await;
    let (_, unknown) = limited
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(outside, unknown, "the same as an asset that does not exist");
    assert!(references(&fast_asked).is_empty());
    let (status, _) = api
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "unknown, with access to all customers"
    );

    crate::supplied_assets::retire(&db, "watchtower", srv)
        .await
        .unwrap();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(details, json!([]));
    assert!(references(&fast_asked).is_empty());
    assert!(references(&slow_asked).is_empty());
}

/// The answer sdk/README.md gives as its example of problems, measures and times.
fn contract_example() -> serde_json::Value {
    let contract = include_str!("../../../../sdk/README.md");
    let block = contract
        .split("```json")
        .skip(1)
        .find(|block| block.contains("\"problems\""))
        .and_then(|block| block.split("```").next())
        .expect("sdk/README.md gives an example of live details with problems");
    serde_json::from_str(block).expect("the example is JSON")
}

/// Agents read the problems, measures and times an add-on gives, and its fields' state, standard
/// measure and when they were read, as the add-on gave them: the example of the add-on contract,
/// read through the agents' API. Problems, times, fields and links come in the order the add-on
/// gave them, and measures as CPU, memory, volumes by name, then the rest in the add-on's order.
/// Volume names read as one name for one volume, and a key the core does not know, at the top or
/// inside a value, is left out rather than making the answer unavailable.
#[sqlx::test]
async fn agents_read_problems_measures_and_times_as_the_addon_gives_them(db: PgPool) {
    let api = Client::new(&db).await;
    let mut answer = contract_example();
    answer["graphs"] = json!([{"label": "CPU", "points": [1, 2, 3]}]);
    answer["measures"][0]["trend"] = json!("rising");
    let volumes = [
        "C:\\", "c:", "C:", " C: ", "C:\\\\", "d:/", "/", "//", "/var/", "/var//", "/Volume1",
        "\\", "C: \\", "/Var /",
    ];
    let (url, _) = fake_addon(move |reference| match reference {
        "volumes" => Answer::Json(json!({
            "state": "ok",
            "measures": volumes.iter().map(|name| json!({
                "label": name, "value": 50, "unit": "percent",
                "measure": format!("volume:{name}")
            })).collect::<Vec<_>>()
        })),
        _ => Answer::Json(answer.clone()),
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    let nas = supplied_asset(&db, brightfield, "NAS-01", "watchtower", "volumes").await;

    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(
        details[0]["details"],
        json!({
            "state": "problem",
            "problems": [
                {"name": "CPU utilization is over 90% for 5 minutes", "state": "problem",
                 "severity": {"en": "High"}, "since": "2026-12-07T07:12:00Z",
                 "url": "https://watchtower.example.com/problems/7731"},
                {"name": "Less than 10% free on C:", "state": "warning",
                 "severity": {"en": "Warning", "it": "Bassa"}}
            ],
            "problems_total": 3,
            "measures": [
                {"label": {"en": "CPU"}, "value": 97.5, "unit": "percent", "state": "problem",
                 "measure": "cpu", "as_of": "2026-12-07T09:58:00Z"},
                {"label": {"en": "Disk C:", "it": "Disco C:"}, "value": 461_708_984_320.0,
                 "unit": "bytes", "max": 511_101_108_224.0, "state": "warning",
                 "measure": "volume:C:"},
                {"label": {"en": "CPU temperature", "it": "Temperatura CPU"}, "value": 71.0,
                 "unit": "celsius"},
                {"label": {"en": "Disk I/O"}, "value": 240.0, "unit": {"text": "IOPS"}}
            ],
            "times": [
                {"label": {"en": "Started", "it": "Avviato"}, "at": "2026-11-21T06:40:00+01:00",
                 "measure": "boot"}
            ],
            "fields": [
                {"label": {"en": "Operating system", "it": "Sistema operativo"},
                 "value": {"en": "Windows Server 2022 Standard"}, "measure": "os"},
                {"label": {"en": "Firewall"}, "value": {"en": "Off", "it": "Disattivato"},
                 "state": "warning", "as_of": "2026-12-07T06:00:00Z"}
            ],
            "links": [{"label": {"en": "Open in Watchtower"},
                       "url": "https://watchtower.example.com/hosts/1042"}]
        })
    );

    let details = api.get(&format!("/api/assets/{nas}/live-details")).await;
    // Each as the name it was given, read by volume name, those of one volume in the order given.
    let read: Vec<(&str, &str)> = details[0]["details"]["measures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["label"]["en"].as_str().unwrap(),
                m["measure"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("/", "volume:/"),
            ("//", "volume:/"),
            ("/var/", "volume:/var"),
            ("/var//", "volume:/var"),
            ("/Var /", "volume:/var"),
            ("/Volume1", "volume:/volume1"),
            ("C:\\", "volume:C:"),
            ("c:", "volume:C:"),
            ("C:", "volume:C:"),
            ("C:", "volume:C:"),
            ("C:\\\\", "volume:C:"),
            ("C: \\", "volume:C:"),
            ("d:/", "volume:D:"),
            ("\\", "volume:\\"),
        ],
        "a drive letter reads as the drive, other names ignore case, spaces around them and \
         trailing separators, the root staying the root"
    );
}

/// A problem's severity is read as a label is, in each language the add-on gave it, so that agents
/// read it in theirs: a single string, as add-ons gave it before, is taken as English, each
/// text is trimmed and an empty one left out; one with no text left is no severity.
#[sqlx::test]
async fn a_problem_s_severity_is_read_in_each_language_the_addon_gave(db: PgPool) {
    let api = Client::new(&db).await;
    let severities = [
        json!({"en": " Warning ", "it": "Bassa"}),
        json!("High"),
        json!({"en": "Average", "it": " "}),
        json!({"it": "Alta"}),
        json!(" "),
        json!({"en": "", "it": "  "}),
        json!({}),
        json!(null),
    ];
    let (url, _) = fake_addon(move |_| {
        Answer::Json(
            json!({"state": "warning", "problems": severities.iter().map(|severity| {
            json!({"name": "Disk full", "state": "warning", "severity": severity})
        }).collect::<Vec<_>>()}),
        )
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let read: Vec<Option<&serde_json::Value>> = details[0]["details"]["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem.get("severity"))
        .collect();
    assert_eq!(
        read,
        [
            Some(&json!({"en": "Warning", "it": "Bassa"})),
            Some(&json!({"en": "High"})),
            Some(&json!({"en": "Average"})),
            Some(&json!({"it": "Alta"})),
            None,
            None,
            None,
            None,
        ]
    );
}

/// A field's value is read as a label is, in each language the add-on gave it, so that agents read
/// it in theirs: a single string, as add-ons gave it before, is taken as English, each text is
/// trimmed and an empty one left out. Unlike a label, a value may be blank, as it could before.
#[sqlx::test]
async fn a_field_s_value_is_read_in_each_language_the_addon_gave(db: PgPool) {
    let api = Client::new(&db).await;
    let values = [
        json!({"en": " Available ", "it": "Disponibile"}),
        json!("Off"),
        json!({"en": "On", "it": " "}),
        json!({"it": "Acceso"}),
        json!(" "),
        json!({}),
    ];
    let (url, _) = fake_addon(move |_| {
        Answer::Json(json!({"state": "ok", "fields": values.iter().map(|value| {
                json!({"label": {"en": "Availability", "it": "Disponibilità"}, "value": value})
            }).collect::<Vec<_>>()}))
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let read: Vec<&serde_json::Value> = details[0]["details"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| &field["value"])
        .collect();
    assert_eq!(
        read,
        [
            &json!({"en": "Available", "it": "Disponibile"}),
            &json!({"en": "Off"}),
            &json!({"en": "On"}),
            &json!({"it": "Acceso"}),
            &json!({}),
            &json!({}),
        ]
    );
}

/// An answer that breaks one rule of problems, measures, times or fields is unavailable as a
/// whole, and the core's log says why; one at each limit is read. Each answer below is an asset
/// of its own, named by what it does.
#[sqlx::test]
async fn an_answer_breaking_a_rule_of_typed_values_is_unavailable_with_the_reason_in_the_log(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let problem = |name: &str| json!({"name": name, "state": "problem"});
    let measure = |extra: serde_json::Value| {
        let mut measure = json!({"label": "CPU", "value": 12.5, "unit": "percent"});
        for (key, value) in extra.as_object().unwrap() {
            measure[key] = value.clone();
        }
        measure
    };
    let time = json!({"label": "Started", "at": "2026-11-21T06:40:00Z"});
    let field = json!({"label": "Firewall", "value": "On"});
    let mut at_the_limits_problem = problem(&"x".repeat(300));
    at_the_limits_problem["severity"] = json!({"en": "x".repeat(50), "it": "x".repeat(50)});
    let mut at_the_limits_fields = vec![field.clone(); 40];
    at_the_limits_fields[0]["value"] = json!({"en": "x".repeat(500), "it": "x".repeat(500)});
    let at_the_limits = json!({
        "state": "ok",
        "problems": vec![at_the_limits_problem; 20],
        "problems_total": 20,
        // Below zero, and above its maximum, a value is still a value.
        "measures": (0..30).map(|n| if n % 2 == 0 {
            measure(json!({"value": 150, "max": 100, "unit": {"text": "x".repeat(20)}}))
        } else {
            measure(json!({"value": -12.5, "unit": "celsius"}))
        }).collect::<Vec<_>>(),
        "times": vec![time.clone(); 10],
        "fields": at_the_limits_fields,
    });
    let cases: Vec<(&str, serde_json::Value, &str)> = vec![
        (
            "21-problems",
            json!({"state": "ok", "problems": vec![problem("Disk full"); 21]}),
            "more than 20 problems",
        ),
        (
            "31-measures",
            json!({"state": "ok", "measures": vec![measure(json!({})); 31]}),
            "more than 30 measures",
        ),
        (
            "11-times",
            json!({"state": "ok", "times": vec![time.clone(); 11]}),
            "more than 10 times",
        ),
        (
            "41-fields",
            json!({"state": "ok", "fields": vec![field.clone(); 41]}),
            "more than 40 fields",
        ),
        (
            "long-problem-name",
            json!({"state": "ok", "problems": [problem(&"x".repeat(301))]}),
            "a problem's name is longer than 300 characters",
        ),
        (
            "long-severity",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "warning",
                   "severity": "x".repeat(51)}]}),
            "a problem's severity is longer than 50 characters",
        ),
        (
            "long-italian-severity",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "warning",
                   "severity": {"en": "Warning", "it": "x".repeat(51)}}]}),
            "a problem's severity is longer than 50 characters",
        ),
        (
            "severity-language-tag",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "warning",
                   "severity": {"EN": "Warning"}}]}),
            "is not a language tag",
        ),
        (
            "severity-as-number",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "warning",
                   "severity": 2}]}),
            "the answer is not live details",
        ),
        (
            "long-value",
            json!({"state": "ok", "fields": [{"label": "Firewall", "value": "x".repeat(501)}]}),
            "a value is longer than 500 characters",
        ),
        (
            "long-italian-value",
            json!({"state": "ok", "fields": [{"label": "Firewall",
                   "value": {"en": "On", "it": "x".repeat(501)}}]}),
            "a value is longer than 500 characters",
        ),
        (
            "value-language-tag",
            json!({"state": "ok", "fields": [{"label": "Firewall", "value": {"EN": "On"}}]}),
            "is not a language tag",
        ),
        (
            "value-as-number",
            json!({"state": "ok", "fields": [{"label": "Firewall", "value": 1}]}),
            "the answer is not live details",
        ),
        (
            "long-measure-label",
            json!({"state": "ok", "measures": [measure(json!({"label": "x".repeat(101)}))]}),
            "a label is longer than 100 characters",
        ),
        (
            "long-time-label",
            json!({"state": "ok", "times": [{"label": "x".repeat(101),
                   "at": "2026-11-21T06:40:00Z"}]}),
            "a label is longer than 100 characters",
        ),
        (
            "long-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": {"text": "x".repeat(21)}}))]}),
            "a unit's text is longer than 20 characters",
        ),
        (
            "long-volume",
            json!({"state": "ok", "measures": [measure(json!({
                "measure": format!("volume:/{}", "x".repeat(200))}))]}),
            "a volume's name is longer than 200 characters",
        ),
        (
            "unknown-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": "kelvin"}))]}),
            "is not a unit",
        ),
        (
            "unit-without-text",
            json!({"state": "ok", "measures": [measure(json!({"unit": {"name": "IOPS"}}))]}),
            "a unit given as an object has no text",
        ),
        (
            "unknown-measure-state",
            json!({"state": "ok", "measures": [measure(json!({"state": "critical"}))]}),
            "unknown variant `critical`",
        ),
        (
            "ok-problem",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "ok"}]}),
            "unknown variant `ok`",
        ),
        (
            "unknown-field-state",
            json!({"state": "ok", "fields": [{"label": "Firewall", "value": "Off",
                   "state": "red"}]}),
            "unknown variant `red`",
        ),
        (
            "unknown-measure",
            json!({"state": "ok", "measures": [measure(json!({"measure": "gpu"}))]}),
            "is not a standard measure",
        ),
        (
            "unknown-field-measure",
            json!({"state": "ok", "fields": [{"label": "OS", "value": "Linux",
                   "measure": "OS"}]}),
            "is not a standard measure",
        ),
        (
            "nameless-volume",
            json!({"state": "ok", "measures": [measure(json!({"measure": "volume:"}))]}),
            "a volume has no name",
        ),
        (
            "not-an-instant",
            json!({"state": "ok", "times": [{"label": "Started", "at": "yesterday"}]}),
            "is not an RFC 3339 instant",
        ),
        (
            "as-of-without-offset",
            json!({"state": "ok", "measures": [measure(json!({"as_of": "2026-12-07 09:58"}))]}),
            "is not an RFC 3339 instant",
        ),
        (
            "script-problem-link",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "problem",
                   "url": "javascript:alert(1)"}]}),
            "is not http or https",
        ),
        (
            "nameless-problem",
            json!({"state": "ok", "problems": [problem(" ")]}),
            "a problem has no name",
        ),
        (
            "total-below-listed",
            json!({"state": "ok", "problems": [problem("Disk full"), problem("CPU busy")],
                   "problems_total": 1}),
            "problems_total is 1, fewer than the 2 problems listed",
        ),
        (
            "value-as-text",
            json!({"state": "ok", "measures": [measure(json!({"value": "12.5"}))]}),
            "the answer is not live details",
        ),
        (
            "zero-max",
            json!({"state": "ok", "measures": [measure(json!({"unit": "bytes", "max": 0}))]}),
            "a measure's max is not above 0",
        ),
        (
            "negative-max",
            json!({"state": "ok", "measures": [measure(json!({"unit": "bytes", "max": -1}))]}),
            "a measure's max is not above 0",
        ),
        // What the add-on gave is cut short in the log, whatever its length.
        (
            "huge-as-of",
            json!({"state": "ok", "measures": [measure(json!({"as_of": "9".repeat(60_000)}))]}),
            "is not an RFC 3339 instant",
        ),
        (
            "huge-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": "u".repeat(60_000)}))]}),
            "is not a unit",
        ),
        (
            "huge-measure",
            json!({"state": "ok", "measures": [measure(json!({"measure": "m".repeat(60_000)}))]}),
            "is not a standard measure",
        ),
        (
            "huge-state",
            json!({"state": "ok", "measures": [measure(json!({"state": "s".repeat(60_000)}))]}),
            "unknown variant",
        ),
        (
            "long-ftp-problem-link",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "problem",
                   "url": format!("ftp://watchtower.example.com/{}", "x".repeat(1960))}]}),
            "is not http or https",
        ),
        (
            "long-relative-link",
            json!({"state": "ok", "fields": [], "links": [{"label": "Open",
                   "url": format!("/hosts/{}", "x".repeat(1990))}]}),
            "is not a URL",
        ),
    ];
    let (url, _) = fake_addon({
        let cases = cases.clone();
        let at_the_limits = at_the_limits.clone();
        move |reference| {
            Answer::Json(
                cases
                    .iter()
                    .find(|(case, _, _)| *case == reference)
                    .map_or(at_the_limits.clone(), |(_, answer, _)| answer.clone()),
            )
        }
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut assets = Vec::new();
    for (case, _, why) in &cases {
        let asset = supplied_asset(&db, brightfield, case, "watchtower", case).await;
        assets.push((asset, *case, *why));
    }
    let limits = supplied_asset(&db, brightfield, "at-the-limits", "watchtower", "limits").await;

    let logs = Logs::default();
    let details = {
        let _capture = logs.capture();
        api.get(&format!("/api/customers/{brightfield}/assets/live-details"))
            .await
    };
    let of = |asset: uuid::Uuid| -> &serde_json::Value {
        &details
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["asset_id"] == json!(asset))
            .unwrap()["details"]
    };
    let read = of(limits);
    assert_eq!(read["problems"].as_array().unwrap().len(), 20);
    assert_eq!(read["problems_total"], 20);
    assert_eq!(read["measures"].as_array().unwrap().len(), 30);
    assert_eq!(read["times"].as_array().unwrap().len(), 10);
    assert_eq!(read["fields"].as_array().unwrap().len(), 40);
    let logs = logs.text();
    for (asset, case, why) in assets {
        assert_eq!(of(asset), &serde_json::Value::Null, "{case}");
        let line = logs
            .lines()
            .find(|line| line.contains(&format!("asset={asset}")))
            .unwrap_or_else(|| panic!("nothing logged of {case}: {logs}"));
        assert!(line.contains(why), "{case}: {line}");
        assert!(line.contains("sdk/README.md"), "{case}: {line}");
        assert!(
            line.len() < 1000,
            "{case}: a line of {} bytes: {line:.1000}",
            line.len()
        );
    }
    assert!(
        !logs.contains(&format!("asset={limits}")),
        "nothing to say of the answer at the limits: {logs}"
    );
}

/// Live details are the agents' to read: an add-on's token does not open them, nor does no one.
#[sqlx::test]
async fn only_agents_read_live_details(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let everything: Vec<String> = crate::addons::SCOPES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let registered =
        crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &[], &everything)
            .await
            .unwrap();
    let bot = Client::new_with_token(&db, &registered.token, api.agent);
    let uri = format!("/api/customers/{brightfield}/assets/live-details");
    let (status, _) = bot.call("GET", &uri, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = Client::anonymous(crate::http::AppState::for_tests(&db))
        .call("GET", &uri, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The specification describes the call the core makes to an add-on for live details, as a
/// webhook beside the events: `GET <url>/assets/{reference}`, signed, answered with the state,
/// fields, links and the remote access the add-on offers, and the problems, measures and times it
/// may give, which an add-on that gives none leaves out.
#[test]
fn the_specification_describes_the_live_details_an_addon_serves() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let operation = &spec["webhooks"]["live_details"]["get"];
    let parameters: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["reference", "hd-timestamp", "hd-signature"]);
    let answer = &operation["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    let name = answer.as_str().unwrap().rsplit('/').next().unwrap();
    let schema = &spec["components"]["schemas"][name];
    let mut fields: Vec<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort();
    assert_eq!(
        fields,
        [
            "fields",
            "links",
            "measures",
            "problems",
            "problems_total",
            "remote_access",
            "state",
            "times"
        ]
    );
    assert_eq!(schema["required"], json!(["state", "fields", "links"]));
}

/// The add-on contract gives the limits the core keeps on problems, measures and times.
#[test]
fn the_addon_contract_gives_the_limits_of_typed_live_details() {
    use crate::live_details::{
        MAX_FIELDS, MAX_MEASURES, MAX_PROBLEM_NAME, MAX_PROBLEMS, MAX_SEVERITY, MAX_TIMES,
        MAX_UNIT_TEXT, MAX_VOLUME_NAME,
    };
    let contract = include_str!("../../../../sdk/README.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for said in [
        format!("Up to {MAX_FIELDS} values"),
        format!("Up to {MAX_PROBLEMS} open problems"),
        format!("at most {MAX_PROBLEM_NAME} characters"),
        format!("at most {MAX_SEVERITY} characters"),
        format!("Up to {MAX_MEASURES} measures"),
        format!("at most {MAX_UNIT_TEXT} characters shown as given"),
        format!("Up to {MAX_TIMES} instants"),
        format!("A volume name has at most {MAX_VOLUME_NAME} characters"),
    ] {
        assert!(
            contract.contains(&said),
            "sdk/README.md does not say {said:?}"
        );
    }
}

/// What a monitoring add-on, Watchtower, says of a server: a measure, a time and a field naming a
/// standard measure each, and besides them a temperature and an antivirus naming none, out of the
/// order agents read measures in.
fn watchtower_answer() -> serde_json::Value {
    json!({
        "state": "warning",
        "problems": [{"name": "Less than 10% free on C:", "state": "warning"}],
        "measures": [
            {"label": "CPU temperature", "value": 71, "unit": "celsius"},
            {"label": "Disk C: by Watchtower", "value": 91, "unit": "percent",
             "measure": "volume:C:"},
            {"label": "CPU by Watchtower", "value": 40, "unit": "percent", "measure": "cpu"}
        ],
        "times": [{"label": "Started by Watchtower", "at": "2026-11-21T06:40:00Z",
                   "measure": "boot"}],
        "fields": [
            {"label": "OS by Watchtower", "value": "Windows Server 2022", "measure": "os"},
            {"label": "Antivirus", "value": "On"}
        ],
        "links": [{"label": "Open in Watchtower",
                   "url": "https://watchtower.example.com/hosts/1042"}]
    })
}

/// What a remote access add-on, Deskreach, says of the same server: the CPU, the volume C: (named
/// as `c: \`), the boot and the operating system as Watchtower does, and the memory, the volume D:,
/// a time and a field Watchtower does not give.
fn deskreach_answer() -> serde_json::Value {
    json!({
        "state": "ok",
        "problems": [{"name": "A reboot is pending", "state": "warning"}],
        "measures": [
            {"label": "Disk D: by Deskreach", "value": 10, "unit": "percent", "measure": "volume:d:"},
            {"label": "Disk C: by Deskreach", "value": 88, "unit": "percent",
             "measure": "volume:c: \\"},
            {"label": "Memory by Deskreach", "value": 60, "unit": "percent", "measure": "memory"},
            {"label": "CPU by Deskreach", "value": 75, "unit": "percent", "measure": "cpu"}
        ],
        "times": [
            {"label": "Started by Deskreach", "at": "2026-11-21T06:41:00Z", "measure": "boot"},
            {"label": "Last seen", "at": "2026-12-07T09:00:00Z"}
        ],
        "fields": [
            {"label": "OS by Deskreach", "value": "Windows", "measure": "os"},
            {"label": "Logged-in user", "value": "ada"}
        ],
        "links": [{"label": "Open in Deskreach",
                   "url": "https://deskreach.example.com/devices/7"}]
    })
}

/// The English labels of what `addon` gave of `asset` in a read of live details, in the order
/// agents read them: its problems' names, then its measures, times, fields and links; `None`
/// when its details are unavailable.
fn shown_by(read: &serde_json::Value, asset: uuid::Uuid, addon: &str) -> Option<[Vec<String>; 5]> {
    let entry = read
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["asset_id"] == json!(asset) && d["addon"] == addon)
        .unwrap_or_else(|| panic!("{addon} gave nothing of {asset}: {read}"));
    let details = &entry["details"];
    if details.is_null() {
        return None;
    }
    let english_of = |list: &str, key: &str| -> Vec<String> {
        details[list]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let text = &item[key];
                        text.get("en").unwrap_or(text).as_str().unwrap().to_owned()
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Some([
        english_of("problems", "name"),
        english_of("measures", "label"),
        english_of("times", "label"),
        english_of("fields", "label"),
        english_of("links", "label"),
    ])
}

/// Owned strings out of `texts`, to compare with what [`shown_by`] gives.
fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| (*t).to_owned()).collect()
}

/// When two add-ons of an asset give the same standard measure, agents read only the value of the
/// add-on that comes first in the order of add-ons, by default the order they were registered in:
/// a measure, time or field, each standard measure on its own, so that the volume C: is the first
/// add-on's and the volume D: and the memory, which only the second gives, are the second's.
/// Values naming no standard measure, problems and links of both are all read, and measures read
/// CPU, memory, volumes by name, then the rest in the add-on's order. Swapping the order swaps who
/// speaks, on the asset's page, beside the customer's assets and on a ticket alike, for an agent
/// limited to the customer, while another customer's assets stay out of reach before any add-on is
/// asked.
#[sqlx::test]
async fn one_addon_speaks_for_each_standard_measure_by_the_order_of_addons(db: PgPool) {
    let admin = Client::new(&db).await;
    let (watchtower, watchtower_asked) = fake_addon(|_| Answer::Json(watchtower_answer())).await;
    addon_at(&db, "watchtower", &watchtower).await;
    let (deskreach, deskreach_asked) = fake_addon(|_| Answer::Json(deskreach_answer())).await;
    addon_at(&db, "deskreach", &deskreach).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    // Deskreach is the source, and comes first in what agents read; Watchtower, registered first,
    // is linked.
    let srv = supplied_asset(&db, brightfield, "SRV-01", "deskreach", "device-7").await;
    link_addon(&db, srv, "watchtower", "host-1042").await;
    let depot = supplied_asset(&db, oakmont, "SRV-OM", "deskreach", "device-9").await;
    link_addon(&db, depot, "watchtower", "host-om").await;
    let number = testing::ticket(&db, brightfield, None, "<cpu@brightfield.test>").await;
    let (status, body) = admin
        .call("PUT", &format!("/api/tickets/{number}/assets/{srv}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let reads = [
        format!("/api/assets/{srv}/live-details"),
        format!("/api/customers/{brightfield}/assets/live-details"),
        format!("/api/tickets/{number}/assets/live-details"),
    ];

    for read in &reads {
        let details = lena.get(read).await;
        assert_eq!(
            shown_by(&details, srv, "watchtower"),
            Some([
                texts(&["Less than 10% free on C:"]),
                texts(&[
                    "CPU by Watchtower",
                    "Disk C: by Watchtower",
                    "CPU temperature"
                ]),
                texts(&["Started by Watchtower"]),
                texts(&["OS by Watchtower", "Antivirus"]),
                texts(&["Open in Watchtower"]),
            ]),
            "{read}: Watchtower, registered first, speaks"
        );
        assert_eq!(
            shown_by(&details, srv, "deskreach"),
            Some([
                texts(&["A reboot is pending"]),
                texts(&["Memory by Deskreach", "Disk D: by Deskreach"]),
                texts(&["Last seen"]),
                texts(&["Logged-in user"]),
                texts(&["Open in Deskreach"]),
            ]),
            "{read}: Deskreach keeps what Watchtower does not give"
        );
    }

    let (status, body) = admin
        .call(
            "PUT",
            "/api/admin/addons/live-details-order",
            Some(json!({"addons": ["deskreach", "watchtower"]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    for read in &reads {
        let details = lena.get(read).await;
        assert_eq!(
            shown_by(&details, srv, "deskreach"),
            Some([
                texts(&["A reboot is pending"]),
                texts(&[
                    "CPU by Deskreach",
                    "Memory by Deskreach",
                    "Disk C: by Deskreach",
                    "Disk D: by Deskreach"
                ]),
                texts(&["Started by Deskreach", "Last seen"]),
                texts(&["OS by Deskreach", "Logged-in user"]),
                texts(&["Open in Deskreach"]),
            ]),
            "{read}: Deskreach, now first, speaks"
        );
        assert_eq!(
            shown_by(&details, srv, "watchtower"),
            Some([
                texts(&["Less than 10% free on C:"]),
                texts(&["CPU temperature"]),
                vec![],
                texts(&["Antivirus"]),
                texts(&["Open in Watchtower"]),
            ]),
            "{read}: Watchtower keeps what names no standard measure"
        );
    }

    watchtower_asked.lock().unwrap().clear();
    deskreach_asked.lock().unwrap().clear();
    for read in [
        format!("/api/assets/{depot}/live-details"),
        format!("/api/customers/{oakmont}/assets/live-details"),
    ] {
        let (status, _) = lena.call("GET", &read, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{read}");
    }
    assert!(watchtower_asked.lock().unwrap().is_empty());
    assert!(deskreach_asked.lock().unwrap().is_empty());
}

/// The next add-on in the order speaks for a standard measure when the one before does not
/// answer: when it answers late, with an error or with something that is not live details, or is
/// switched off, agents read the next one's CPU.
#[sqlx::test]
async fn the_next_addon_speaks_when_the_preferred_one_does_not_answer(db: PgPool) {
    let api = Client::new(&db).await;
    let (watchtower, _) = fake_addon(|reference| match reference {
        "late" => Answer::Late(Duration::from_secs(5), watchtower_answer()),
        "failing" => Answer::Status(StatusCode::INTERNAL_SERVER_ERROR),
        "broken" => Answer::Json(json!({"state": "fine"})),
        _ => Answer::Json(watchtower_answer()),
    })
    .await;
    addon_at(&db, "watchtower", &watchtower).await;
    let (deskreach, _) = fake_addon(|_| Answer::Json(deskreach_answer())).await;
    addon_at(&db, "deskreach", &deskreach).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut assets = Vec::new();
    for reference in ["late", "failing", "broken", "answering"] {
        let asset = supplied_asset(&db, brightfield, reference, "deskreach", reference).await;
        link_addon(&db, asset, "watchtower", reference).await;
        assets.push(asset);
    }
    let answering = assets[3];
    let deskreach_cpu = |details: &serde_json::Value, asset| {
        shown_by(details, asset, "deskreach").unwrap()[1].contains(&"CPU by Deskreach".to_owned())
    };

    let details = api
        .get(&format!("/api/customers/{brightfield}/assets/live-details"))
        .await;
    for (asset, why) in assets[..3].iter().zip(["late", "failing", "broken"]) {
        assert_eq!(shown_by(&details, *asset, "watchtower"), None, "{why}");
        assert!(deskreach_cpu(&details, *asset), "{why}");
    }
    assert!(!deskreach_cpu(&details, answering), "Watchtower answers");

    let (status, body) = api
        .call(
            "PUT",
            "/api/admin/addons/watchtower/enabled",
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let details = api
        .get(&format!("/api/assets/{answering}/live-details"))
        .await;
    assert_eq!(shown_by(&details, answering, "watchtower"), None);
    assert!(deskreach_cpu(&details, answering), "switched off");
}

/// A value of a standard measure read more than 15 minutes ago yields to the first later add-on in
/// the order whose value of it is current, read within 15 minutes or without saying when; when no
/// later one is, the preferred add-on's shows however old it is. Measures, times and fields alike,
/// by the core's clock: Deskreach, first, read the volume C: 20 minutes ago and Watchtower now, so
/// agents read Watchtower's; Deskreach read the volume D: 10 minutes ago, and keeps it until it is
/// more than 15 minutes old; of the volume E:, Watchtower's is old too, and Alarms', third, is
/// current; of the volume F:, every add-on's is old, and Deskreach's shows. An add-on with one old
/// value of a standard measure yields that measure as a whole, its current values of it with it.
/// Values naming no standard measure are never dropped, however old, and an asset with one add-on
/// shows all it gives.
#[sqlx::test]
async fn a_standard_measure_read_long_ago_yields_to_a_current_one_of_the_next_addon(db: PgPool) {
    let api = Client::new(&db).await;
    let state = crate::http::AppState {
        clock: crate::clock::Clock::test(),
        ..api.state.clone()
    };
    let api = api.in_state(state.clone());
    let now = state.clock.now();
    let ago = |minutes: i64| {
        (now - time::Duration::minutes(minutes))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    };
    let volume = |label: &str, volume: &str, as_of: &str| {
        json!({"label": label, "value": 50, "unit": "percent", "measure": format!("volume:{volume}"),
               "as_of": as_of})
    };
    let deskreach_says = json!({
        "state": "ok",
        "measures": [
            volume("Disk C: by Deskreach", "C:", &ago(20)),
            volume("Disk D: by Deskreach", "D:", &ago(10)),
            volume("Disk E: by Deskreach", "E:", &ago(20)),
            volume("Disk F: by Deskreach", "F:", &ago(20)),
            {"label": "Memory by Deskreach", "value": 60, "unit": "percent", "measure": "memory",
             "as_of": ago(0)},
            {"label": "CPU temperature", "value": 71, "unit": "celsius", "as_of": ago(500_000)}
        ],
        "times": [{"label": "Started by Deskreach", "at": ago(30_000), "measure": "boot",
                   "as_of": ago(20)}],
        "fields": [
            {"label": "OS by Deskreach", "value": "Windows", "measure": "os", "as_of": ago(16)},
            {"label": "Memory slots by Deskreach", "value": "2 of 4", "measure": "memory",
             "as_of": ago(20)},
            {"label": "Antivirus", "value": "On", "as_of": ago(500_000)}
        ],
        "links": []
    });
    let watchtower_says = json!({
        "state": "ok",
        "measures": [
            volume("Disk C: by Watchtower", "C:", &ago(0)),
            volume("Disk D: by Watchtower", "D:", &ago(0)),
            volume("Disk E: by Watchtower", "E:", &ago(30)),
            volume("Disk F: by Watchtower", "F:", &ago(30)),
            {"label": "Memory by Watchtower", "value": 55, "unit": "percent", "measure": "memory"}
        ],
        "times": [{"label": "Started by Watchtower", "at": ago(30_001), "measure": "boot"}],
        "fields": [{"label": "OS by Watchtower", "value": "Windows Server 2022", "measure": "os"}],
        "links": []
    });
    let alarms_says = json!({
        "state": "ok",
        "measures": [
            volume("Disk E: by Alarms", "E:", &ago(1)),
            volume("Disk F: by Alarms", "F:", &ago(40))
        ],
        "fields": [],
        "links": []
    });
    for (name, says) in [
        ("deskreach", deskreach_says),
        ("watchtower", watchtower_says),
        ("alarms", alarms_says),
    ] {
        let (url, _) = fake_addon(move |_| Answer::Json(says.clone())).await;
        addon_at(&db, name, &url).await;
    }
    let (status, body) = api
        .call(
            "PUT",
            "/api/admin/addons/live-details-order",
            Some(json!({"addons": ["deskreach", "watchtower", "alarms"]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "deskreach", "device-7").await;
    link_addon(&db, srv, "watchtower", "host-1042").await;
    link_addon(&db, srv, "alarms", "alarm-3").await;
    let lone = supplied_asset(&db, brightfield, "PC-07", "deskreach", "device-8").await;
    let read = format!("/api/customers/{brightfield}/assets/live-details");
    // Measures, times and fields of each add-on, as agents read them.
    let values = |details: &serde_json::Value, asset, addon| {
        let [_, measures, times, fields, _] = shown_by(details, asset, addon).unwrap();
        [measures, times, fields]
    };

    let details = api.get(&read).await;
    assert_eq!(
        values(&details, srv, "deskreach"),
        [
            texts(&[
                "Disk D: by Deskreach",
                "Disk F: by Deskreach",
                "CPU temperature"
            ]),
            vec![],
            texts(&["Antivirus"]),
        ],
        "Deskreach keeps what it read 10 minutes ago, what nobody read since and what names no \
         standard measure"
    );
    assert_eq!(
        values(&details, srv, "watchtower"),
        [
            texts(&["Memory by Watchtower", "Disk C: by Watchtower"]),
            texts(&["Started by Watchtower"]),
            texts(&["OS by Watchtower"]),
        ],
        "Watchtower's current values take the place of Deskreach's old ones"
    );
    assert_eq!(
        values(&details, srv, "alarms"),
        [texts(&["Disk E: by Alarms"]), vec![], vec![]],
        "Alarms is the first after Deskreach whose volume E: is current"
    );
    assert_eq!(
        values(&details, lone, "deskreach"),
        [
            texts(&[
                "Memory by Deskreach",
                "Disk C: by Deskreach",
                "Disk D: by Deskreach",
                "Disk E: by Deskreach",
                "Disk F: by Deskreach",
                "CPU temperature"
            ]),
            texts(&["Started by Deskreach"]),
            texts(&["OS by Deskreach", "Memory slots by Deskreach", "Antivirus"]),
        ],
        "an asset with one add-on shows all it gives, however old"
    );

    // Deskreach's volume D: is now 15 minutes old, which is not more than 15.
    state.clock.advance(Duration::from_secs(5 * 60));
    let details = api.get(&read).await;
    assert!(
        values(&details, srv, "deskreach")[0].contains(&"Disk D: by Deskreach".to_owned()),
        "15 minutes old"
    );
    assert!(!values(&details, srv, "watchtower")[0].contains(&"Disk D: by Watchtower".to_owned()));

    state.clock.advance(Duration::from_secs(1));
    let details = api.get(&read).await;
    assert!(
        !values(&details, srv, "deskreach")[0].contains(&"Disk D: by Deskreach".to_owned()),
        "a second more than 15 minutes old"
    );
    assert!(values(&details, srv, "watchtower")[0].contains(&"Disk D: by Watchtower".to_owned()));
}

/// Those who manage add-ons read and set the order of add-ons for live details, by default the
/// order of registration, an add-on registered later going last. An order is the whole list, each
/// add-on once: one naming an add-on that does not exist, naming one twice or leaving one out is
/// refused with what to do, and changes nothing. Agents whose role does not manage add-ons neither
/// read nor set it.
#[sqlx::test]
async fn those_who_manage_addons_read_and_set_the_order_of_addons(db: PgPool) {
    use crate::roles::Permission;
    let path = "/api/admin/addons/live-details-order";
    let admin = Client::new(&db).await;
    // No add-on here gives a display name.
    let order = |names: &[&str]| json!({"addons": names, "display_names": vec![serde_json::Value::Null; names.len()]});
    assert_eq!(admin.get(path).await, order(&[]));
    for name in ["watchtower", "deskreach", "alarms"] {
        addon_at(&db, name, "http://192.0.2.10:8080").await;
    }
    assert_eq!(
        admin.get(path).await,
        order(&["watchtower", "deskreach", "alarms"])
    );

    let manager = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageAddons],
        &CustomerAccess::All,
    )
    .await;
    let (status, body) = manager
        .call(
            "PUT",
            path,
            Some(order(&["alarms", "watchtower", "deskreach"])),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        manager.get(path).await,
        order(&["alarms", "watchtower", "deskreach"])
    );
    addon_at(&db, "printers", "http://192.0.2.11:8080").await;
    let now = order(&["alarms", "watchtower", "deskreach", "printers"]);
    assert_eq!(manager.get(path).await, now, "a new add-on goes last");

    for (given, why) in [
        (
            order(&["alarms", "watchtower", "deskreach", "printers", "nobody"]),
            "The order names \"nobody\", which is no add-on: reload the add-ons and list each \
             of them once.",
        ),
        (
            order(&["alarms", "watchtower", "alarms", "deskreach", "printers"]),
            "The order names the add-on alarms twice: list each add-on once.",
        ),
        (
            order(&["alarms", "watchtower", "deskreach"]),
            "The order leaves out the add-on printers: reload the add-ons, as one may have been \
             registered since, and list each of them once.",
        ),
    ] {
        let (status, body) = manager.call("PUT", path, Some(given.clone())).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::CONFLICT, Some(why)),
            "{given}"
        );
    }
    // A name that is no add-on comes back cut, as long as the request lets it be.
    let long = "n".repeat(5000);
    let given = order(&["alarms", "watchtower", "deskreach", "printers", &long]);
    let (status, body) = manager.call("PUT", path, Some(given)).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (
            StatusCode::CONFLICT,
            Some(
                format!(
                    "The order names \"{}…\", which is no add-on: reload the add-ons and list \
                     each of them once.",
                    "n".repeat(40)
                )
                .as_str()
            )
        )
    );
    assert_eq!(manager.get(path).await, now, "nothing changed");

    let reader = agent_with(&db, "rita@northgate.test", &[], &CustomerAccess::All).await;
    for (method, body) in [("GET", None), ("PUT", Some(order(&["printers"])))] {
        let (status, body) = reader.call(method, path, body).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (
                StatusCode::FORBIDDEN,
                Some("Your role does not allow managing add-ons.")
            ),
            "{method}"
        );
    }
    assert_eq!(admin.get(path).await, now);
}
