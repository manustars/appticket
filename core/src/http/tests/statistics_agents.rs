//! Figures per agent on the statistics page (docs/domain-rules.md, "Statistics"; ADR 0021): none while
//! they are off, whatever the role; once on, one's own for every agent and the others' for who has the
//! permission, within the customer access. Every tab says whether they are on and takes the filter by
//! agent alike, and the Team tab has the tickets of each.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::statistics::Desk;
use super::statistics_export::File;
use super::{ADA, Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const FIGURES: &str = "/api/figures-per-agent";
const AGENTS: &str = "/api/statistics/agents";
const TABS: [&str; 5] = ["overview", "sla", "times", "customers", "team"];
const OK: StatusCode = StatusCode::OK;
/// The day of the tickets, in Rome, and an instant of it when they are read.
const DAY: &str = "from=2026-03-03&to=2026-03-03";
const NOON: &str = "2026-03-03T11:00:00Z";

/// A desk with an SLA, two customers and their tickets of a day, read at noon by:
/// - Marco, the Administrator, whom no ticket is assigned to;
/// - Dora, whose role has the permission to see the figures of other agents;
/// - Lena, whose role has it too, limited to Brightfield;
/// - Nina, whose role has other permissions.
struct Team {
    desk: Desk,
    oakmont: Uuid,
    dora: Uuid,
    lena: Uuid,
    nina: Uuid,
    /// Deactivated since, with a closed ticket of Oakmont.
    omar: Uuid,
}

impl Team {
    async fn new(db: PgPool) -> Team {
        let desk = super::statistics_sla::desk(db).await;
        let oakmont = testing::customer(&desk.db, "Oakmont").await;
        let sees = [Permission::ViewFiguresOfOtherAgents];
        let works = [Permission::WorkTickets, Permission::AssignTickets];
        let all = CustomerAccess::All;
        let limited = CustomerAccess::Only(vec![desk.brightfield]);
        let agent = async |name: &str, permissions: &[Permission], access: &CustomerAccess| {
            let email = format!("{name}@northgate.test");
            agent_with(&desk.db, &email, permissions, access)
                .await
                .agent
        };
        let nina = agent("nina", &works, &all).await;
        let omar = agent("omar", &works, &all).await;
        let dora = agent("dora", &sees, &all).await;
        let lena = agent("lena", &sees, &limited).await;

        let assigned = async |number: i64, agent: Uuid| {
            let uri = format!("/api/tickets/{number}/assignee");
            desk.puts(&uri, json!({"agent_id": agent})).await;
        };
        // Nina's: one replied to and resolved, one that waits and two open, one of them of Oakmont.
        let solved = desk.writes(ADA, "2026-03-03T07:00:00Z").await;
        assigned(solved, nina).await;
        desk.replies(solved, "open", "2026-03-03T07:30:00Z").await;
        desk.moves(solved, &[("resolved", "2026-03-03T09:00:00Z")])
            .await;
        let waits = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
        assigned(waits, nina).await;
        desk.moves(waits, &[("waiting", "2026-03-03T09:00:00Z")])
            .await;
        for customer in [desk.brightfield, oakmont] {
            assigned(desk.opens(customer, "2026-03-03T09:00:00Z").await, nina).await;
        }
        // Dora's, open; two that nobody has, one resolved and one of Oakmont, open; and
        // Omar's, closed.
        let open = desk.opens(desk.brightfield, "2026-03-03T09:00:00Z").await;
        assigned(open, dora).await;
        let nobody_s = desk.opens(desk.brightfield, "2026-03-03T09:00:00Z").await;
        desk.moves(nobody_s, &[("resolved", "2026-03-03T10:00:00Z")])
            .await;
        desk.opens(oakmont, "2026-03-03T09:00:00Z").await;
        let closed = desk.opens(oakmont, "2026-03-03T09:00:00Z").await;
        assigned(closed, omar).await;
        let ends = [
            ("resolved", "2026-03-03T10:00:00Z"),
            ("closed", "2026-03-03T10:30:00Z"),
        ];
        desk.moves(closed, &ends).await;
        let uri = format!("/api/admin/agents/{omar}/deactivate");
        let (status, answer) = desk.admin().await.call("POST", &uri, None).await;
        assert!(status.is_success(), "{answer}");
        desk.at(NOON);
        Team {
            desk,
            oakmont,
            dora,
            lena,
            nina,
            omar,
        }
    }

    async fn turned(&self, on: bool) {
        let body = json!({"on": on, "acknowledged": on});
        self.desk.puts(FIGURES, body).await;
    }

    async fn agent(&self, name: &str) -> Client {
        self.desk.signed_in(&format!("{name}@northgate.test")).await
    }

    async fn marco(&self) -> Uuid {
        let agents = self.desk.admin().await.get("/api/agents").await;
        let marco = |agent: &&Value| agent["name"] == "marco";
        let found = agents.as_array().unwrap().iter().find(marco).unwrap();
        found["id"].as_str().unwrap().parse().unwrap()
    }
}

async fn tab(agent: &Client, tab: &str, more: &str) -> Value {
    agent
        .get(&format!("/api/statistics/{tab}?{DAY}{more}"))
        .await
}

/// The status and the words of the answer to `tab` filtered on `on`.
async fn filtered(agent: &Client, tab: &str, on: Uuid) -> (StatusCode, Value) {
    let uri = format!("/api/statistics/{tab}?{DAY}&agent={on}");
    agent.call("GET", &uri, None).await
}

/// How many tickets: open now, waiting for the help desk, waiting and resolved.
fn load(load: &Value) -> [i64; 4] {
    ["open_now", "waiting_for_help_desk", "waiting", "resolved"]
        .map(|figure| load[figure].as_i64().unwrap())
}

/// The rows by agent of the Team tab, in their order.
fn rows(team: &Value) -> Vec<(&str, [i64; 4])> {
    let agents = team["by_agent"]["agents"].as_array().unwrap();
    agents
        .iter()
        .map(|row| (row["name"].as_str().unwrap(), load(row)))
        .collect()
}

fn names(agents: &Value) -> Vec<&str> {
    let agents = agents.as_array().unwrap();
    agents.iter().map(|a| a["name"].as_str().unwrap()).collect()
}

/// While figures per agent are off no tab names an agent or takes a filter on one, whatever the role
/// and whoever is asked for, oneself and nobody at all included: all are refused in the same words. So
/// too once they are turned off again.
#[sqlx::test]
async fn while_off_there_is_no_figure_of_an_agent_for_anybody(db: PgPool) {
    let team = Team::new(db).await;
    for again in [false, true] {
        if again {
            team.turned(true).await;
            team.turned(false).await;
        }
        for (name, own) in [
            ("marco", team.marco().await),
            ("dora", team.dora),
            ("lena", team.lena),
            ("nina", team.nina),
        ] {
            let agent = team.agent(name).await;
            assert_eq!(agent.get(AGENTS).await, json!([]), "{name}");
            for of in TABS {
                let answer = tab(&agent, of, "").await;
                let off = json!({"on": false, "since": null});
                assert_eq!(answer["figures_per_agent"], off, "{name} {of}");
                let written = answer.to_string();
                for other in ["dora", "lena", "marco", "nina", "omar"] {
                    assert!(!written.contains(other), "{other} in {of} for {name}");
                }
                let (status, words) = filtered(&agent, of, own).await;
                assert_eq!(status, StatusCode::CONFLICT, "{name} {of}: {words}");
                for on in [team.nina, team.omar, Uuid::new_v4()] {
                    let refused = filtered(&agent, of, on).await;
                    assert_eq!(refused, (status, words.clone()), "{name} {of}");
                }
            }
            let answer = tab(&agent, "team", "").await;
            assert_eq!(answer["by_agent"], Value::Null, "{name}");
        }
    }
}

/// Once they are on, every tab says so, and since when, to every agent. One without the permission
/// sees the tickets assigned to them alone, may filter on themself, and is refused anyone else, in the
/// same words whether there is such an agent or not.
#[sqlx::test]
async fn once_on_every_agent_sees_their_own(db: PgPool) {
    let team = Team::new(db).await;
    team.turned(true).await;
    for name in ["marco", "dora", "lena", "nina"] {
        let agent = team.agent(name).await;
        for of in TABS {
            let answer = tab(&agent, of, "").await;
            let on = json!({"on": true, "since": NOON});
            assert_eq!(answer["figures_per_agent"], on, "{name} {of}");
        }
    }

    let nina = team.agent("nina").await;
    let answer = tab(&nina, "team", "").await;
    assert_eq!(rows(&answer), [("nina", [3, 2, 1, 1])]);
    assert_eq!(answer["by_agent"]["unassigned"], Value::Null);
    assert_eq!(names(&nina.get(AGENTS).await), ["nina"]);
    for of in TABS {
        assert_eq!(filtered(&nina, of, team.nina).await.0, OK, "{of}");
        let unknown = filtered(&nina, of, Uuid::new_v4()).await;
        assert_eq!(unknown.0, StatusCode::FORBIDDEN, "{of}");
        for other in [team.dora, team.lena, team.omar, team.marco().await] {
            assert_eq!(filtered(&nina, of, other).await, unknown, "{of}");
        }
    }
}

/// With the permission every agent has a row, in the order of their names whatever the figures, also
/// with no ticket, with the deactivated ones a ticket counted is still assigned to and the tickets of
/// nobody apart. The filters narrow them, and one on an agent leaves that row alone.
#[sqlx::test]
async fn with_the_permission_every_agent_has_a_row_by_name(db: PgPool) {
    let team = Team::new(db).await;
    team.turned(true).await;
    for name in ["marco", "dora"] {
        let agent = team.agent(name).await;
        let answer = tab(&agent, "team", "").await;
        let expected = [
            ("dora", [1, 1, 0, 0]),
            ("lena", [0; 4]),
            ("marco", [0; 4]),
            ("nina", [3, 2, 1, 1]),
            ("omar", [0, 0, 0, 1]),
        ];
        assert_eq!(rows(&answer), expected);
        assert_eq!(load(&answer["by_agent"]["unassigned"]), [1, 1, 0, 1]);
        let deactivated = answer["by_agent"]["agents"].as_array().unwrap().iter();
        let deactivated: Vec<_> = deactivated.map(|row| row["deactivated"] == true).collect();
        assert_eq!(deactivated, [false, false, false, false, true]);
        let agents = agent.get(AGENTS).await;
        assert_eq!(names(&agents), ["dora", "lena", "marco", "nina", "omar"]);
        assert_eq!(agents[4]["deactivated"], true);

        let answer = tab(&agent, "team", &format!("&agent={}", team.dora)).await;
        assert_eq!(rows(&answer), [("dora", [1, 1, 0, 0])]);
        assert_eq!(answer["by_agent"]["unassigned"], Value::Null);
        let answer = tab(&agent, "team", &format!("&agent={}", Uuid::new_v4())).await;
        assert_eq!(rows(&answer), []);
        assert_eq!(answer["open_now"]["tickets"], 0);
    }
    let marco = team.agent("marco").await;
    let answer = tab(&marco, "team", "&origin=mail").await;
    assert_eq!(rows(&answer)[3], ("nina", [1, 0, 1, 1]));
    // On another day none was resolved, and those open are open whatever the day.
    let earlier = "/api/statistics/team?from=2026-03-02&to=2026-03-02";
    let answer = marco.get(earlier).await;
    assert_eq!(rows(&answer)[3..], [("nina", [3, 2, 1, 0])]);
}

/// An agent limited to some customers sees with the permission the tickets of those customers alone,
/// and is named no agent they could not know of: one deactivated whose tickets are all outside their
/// access is told as one that does not exist.
#[sqlx::test]
async fn a_limited_agent_sees_the_figures_on_their_customers(db: PgPool) {
    let team = Team::new(db).await;
    team.turned(true).await;
    let lena = team.agent("lena").await;
    let answer = tab(&lena, "team", "").await;
    let expected = [
        ("dora", [1, 1, 0, 0]),
        ("lena", [0; 4]),
        ("marco", [0; 4]),
        ("nina", [2, 1, 1, 1]),
    ];
    assert_eq!(rows(&answer), expected);
    assert_eq!(load(&answer["by_agent"]["unassigned"]), [0, 0, 0, 1]);
    let named = ["dora", "lena", "marco", "nina"];
    assert_eq!(names(&lena.get(AGENTS).await), named);
    for of in TABS {
        let of_nina = tab(&lena, of, &format!("&agent={}", team.nina)).await;
        assert!(!of_nina.to_string().contains("Oakmont"), "{of}");
        let of_omar = filtered(&lena, of, team.omar).await;
        assert_eq!(of_omar, filtered(&lena, of, Uuid::new_v4()).await, "{of}");
    }
    let overview = tab(&lena, "overview", &format!("&agent={}", team.nina)).await;
    assert_eq!(overview["opened"]["value"], 3);
}

/// Filtered on an agent every tab counts the tickets assigned to them now and no other, whoever did
/// the work on them, the same for the agent and for who may see their figures; and it agrees with the
/// agent's row.
#[sqlx::test]
async fn every_tab_is_filtered_on_an_agent(db: PgPool) {
    let team = Team::new(db).await;
    team.turned(true).await;
    for name in ["marco", "dora", "nina"] {
        let agent = team.agent(name).await;
        let of = async |of: &str| tab(&agent, of, &format!("&agent={}", team.nina)).await;

        let overview = of("overview").await;
        assert_eq!(overview["opened"]["value"], 4);
        assert_eq!(overview["resolved"]["value"], 1);
        assert_eq!(
            overview["open_now"],
            json!({"tickets": 3, "waiting_for_help_desk": 2, "unassigned": 0})
        );
        assert_eq!(overview["over_time"]["buckets"][0]["open_at_end"], 3);
        let sla = of("sla").await;
        assert_eq!(sla["met"]["value"], 2);
        assert_eq!(sla["now"]["of"], 3);
        let times = of("times").await;
        assert_eq!(times["first_response"]["median_seconds"], 30 * 60);
        assert_eq!(times["solution"]["tickets"], 1);
        assert_eq!(times["single_reply"]["of"], 1);
        let customers = of("customers").await;
        let opened = customers["by_customer"].as_array().unwrap().iter();
        let opened: Vec<_> = opened.map(|row| row["opened"].clone()).collect();
        assert_eq!(opened, [3, 1]);
        assert_eq!(customers["requesters"]["requesters"][0]["tickets"], 2);
        let team = of("team").await;
        assert_eq!(rows(&team), [("nina", [3, 2, 1, 1])]);
        assert_eq!(team["open_now"], overview["open_now"]);
    }
}

/// The file of the tickets says who each is assigned to only while figures per agent are on, and only to
/// who may see those of others, on the customers of their customer access: else it has no such column,
/// also for an agent who filters on themself, and names nobody. It takes the filter on an agent as every
/// tab does, and refuses it in the same words.
#[sqlx::test]
async fn the_file_names_the_assignees_only_to_who_may_see_them(db: PgPool) {
    let team = Team::new(db).await;
    let agents = [
        ("marco", team.marco().await, true),
        ("dora", team.dora, true),
        ("lena", team.lena, true),
        ("nina", team.nina, false),
    ];
    for on in [false, true, false] {
        team.turned(on).await;
        for (name, own, permitted) in agents {
            let agent = team.agent(name).await;
            let file = File::of(&agent, DAY).await;
            if on && permitted {
                let mut assignees = file.column("assignee");
                assignees.sort();
                let all = ["", "", "dora", "nina", "nina", "nina", "nina", "omar"];
                let within = ["", "dora", "nina", "nina", "nina"];
                let expected = if name == "lena" { &within[..] } else { &all };
                assert_eq!(assignees, expected, "{name}");
                assert!(file.columns().ends_with(";assignee"));
            } else {
                assert!(!file.columns().contains("assignee"), "{name}");
                for other in ["dora", "lena", "marco", "nina", "omar"] {
                    assert!(!file.text.contains(other), "{other} for {name}");
                }
            }
            for of in [own, team.nina, team.omar, Uuid::new_v4()] {
                let (status, words) = filtered(&agent, "overview", of).await;
                let answer = filtered(&agent, "export", of).await;
                assert_eq!(answer.0, status, "{name}");
                if status != OK {
                    assert_eq!(answer.1, words, "{name}");
                    continue;
                }
                let file = File::of(&agent, &format!("{DAY}&agent={of}")).await;
                let tickets = file.column("number").len();
                assert_eq!(words["opened"]["value"], tickets, "{name}");
                assert_eq!(file.columns().contains("assignee"), permitted, "{name}");
            }
        }
    }
}

/// The file of the report for a customer never says who a ticket is assigned to, also while figures per
/// agent are on and for an agent who may see those of others: else it is the file of the page filtered on
/// that customer, for each agent within their customer access. It is of one customer, and of no agent.
#[sqlx::test]
async fn the_file_for_a_customer_names_no_agent_whatever_is_on(db: PgPool) {
    let team = Team::new(db).await;
    let brightfield = team.desk.brightfield;
    let oakmont = team.oakmont;
    for on in [false, true] {
        team.turned(on).await;
        for (name, of_oakmont) in [("marco", 3), ("dora", 3), ("lena", 0), ("nina", 3)] {
            let agent = team.agent(name).await;
            // The file says whose it is, unless the customer is outside the agent's access.
            let called = if name == "lena" {
                "for-the-customer"
            } else {
                "for-Oakmont"
            };
            for (customer, tickets, called) in [
                (brightfield, 5, "for-Brightfield"),
                (oakmont, of_oakmont, called),
            ] {
                let query = format!("{DAY}&customer={customer}");
                let page = File::of(&agent, &query).await;
                let report = File::of(&agent, &format!("{query}&for_customer=true")).await;
                assert_eq!(report.column("number").len(), tickets, "{name}");
                assert!(!report.columns().contains("assignee"), "{name}");
                for other in ["dora", "lena", "marco", "nina", "omar"] {
                    assert!(!report.text.contains(other), "{other} for {name}");
                }
                let without_assignee = page.columns().trim_end_matches(";assignee");
                assert_eq!(report.columns(), without_assignee, "{name}");
                assert_eq!(report.column("number"), page.column("number"), "{name}");
                assert_eq!(page.columns() != without_assignee, on && name != "nina");
                let file_name = format!("tickets_2026-03-03_2026-03-03_{called}.csv");
                assert_eq!(
                    report.headers["content-disposition"],
                    format!("attachment; filename=\"{file_name}\"")
                );
            }
        }
    }

    let dora = team.agent("dora").await;
    let of = format!("&customer={brightfield}");
    for (more, why) in [
        (
            "&for_customer=true".to_owned(),
            "A report for the customer needs a filter on one customer.",
        ),
        (
            format!("{of}&agent={}&for_customer=true", team.dora),
            "A report for the customer takes no filter on an agent: take it off.",
        ),
        (
            format!("{of}&for_customer=yes"),
            "The parameter for_customer must be true or false.",
        ),
    ] {
        let uri = format!("/api/statistics/export?{DAY}{more}");
        let answer = dora.call("GET", &uri, None).await;
        assert_eq!(
            answer,
            (StatusCode::BAD_REQUEST, json!({"error": why})),
            "{more}"
        );
    }
}

/// A ticket counts for the agent it is assigned to when the figures are read, with its past: given to
/// another, it is theirs, also when it was resolved before.
#[sqlx::test]
async fn a_ticket_counts_for_the_agent_it_is_assigned_to_now(db: PgPool) {
    let team = Team::new(db).await;
    team.turned(true).await;
    let admin = team.desk.admin().await;
    let list = admin.get("/api/tickets?state=resolved").await;
    let resolved = super::numbers(&list);
    assert_eq!(resolved.len(), 2);
    for number in resolved {
        let uri = format!("/api/tickets/{number}/assignee");
        team.desk.puts(&uri, json!({"agent_id": team.dora})).await;
    }
    let answer = tab(&admin, "team", "").await;
    assert_eq!(rows(&answer)[0], ("dora", [1, 1, 0, 2]));
    assert_eq!(rows(&answer)[3], ("nina", [3, 2, 1, 0]));
}

/// The tickets resolved by agent are known only from when the core keeps changes of state: over a
/// period that starts earlier the table says from which day they are complete, while one of the tickets
/// it counts is that old. It is said of them alone, as the other figures of the tab miss nothing, and
/// they are compared with no period before.
#[sqlx::test]
async fn the_tickets_resolved_by_agent_say_from_when_they_are_complete(db: PgPool) {
    let team = Team::new(db).await;
    // After the first of Nina's tickets was opened, and before every other.
    team.desk
        .keeps_changes_of_state_since("2026-03-03T07:30:00Z")
        .await;
    let of = async |name: &str, query: &str| {
        let uri = format!("/api/statistics/team?{query}");
        let answer = team.agent(name).await.get(&uri).await;
        assert_eq!(answer["complete_from"], Value::Null, "{name} {query}");
        answer["by_agent"].clone()
    };
    assert_eq!(of("marco", DAY).await, Value::Null);
    team.turned(true).await;
    let said = "resolved_complete_from";
    let next_day = "from=2026-03-04&to=2026-03-04";
    for name in ["marco", "dora", "lena", "nina"] {
        assert_eq!(of(name, DAY).await[said], "2026-03-04", "{name}");
        assert_eq!(of(name, next_day).await[said], Value::Null, "{name}");
    }
    // None of Dora's tickets is that old.
    let of_dora = format!("{DAY}&agent={}", team.dora);
    assert_eq!(of("marco", &of_dora).await[said], Value::Null);
}

#[sqlx::test]
async fn an_agent_to_filter_on_is_given_by_id(db: PgPool) {
    let team = Team::new(db).await;
    let admin = team.agent("marco").await;
    for of in TABS {
        let uri = format!("/api/statistics/{of}?agent=nina");
        let (status, _) = admin.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{of}");
    }
}
