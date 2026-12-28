//! The inbox within the customer access (ADR 0012): a limited agent sees, and sorts, only the
//! messages attributed for certain to one of their customers, towards their customers and their
//! tickets; messages from unidentified senders are for agents with access to all customers.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, address_refused, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield and Oakmont, each with its mail domain, a ticket and a departed requester who
/// wrote to the inbox: Ada of Brightfield and Otto of Oakmont. Other messages wait from senders
/// that lead to no customer for certain: Cleo, a departed requester of Brightfield who writes
/// from Oakmont's domain; Bea, registered with Brightfield after she wrote; someone nobody knows;
/// and a message without a readable sender. Lena, limited to Brightfield, Ines, limited to both,
/// Nadia, limited to none, and Omar, with access to all customers, sort the inbox; Rita, limited
/// to Brightfield, may not.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    brightfield_ticket: i64,
    oakmont_ticket: i64,
    from_ada: Uuid,
    from_otto: Uuid,
    from_cleo: Uuid,
    from_bea: Uuid,
    from_someone: Uuid,
    unreadable: Uuid,
    lena: Client,
    ines: Client,
    nadia: Client,
    rita: Client,
    omar: Client,
}

/// Every sender of the desk's messages, in the order they arrived.
const EVERY_SENDER: [&str; 6] = [
    "ada@brightfield.test",
    "otto@oakmont.test",
    "cleo@oakmont.test",
    "bea@brightfield.test",
    "someone@elsewhere.test",
    "(unreadable)",
];

async fn departed(db: &PgPool, customer: Uuid, address: &str) {
    let requester = testing::requester(db, customer, address).await;
    crate::requesters::depart(db, requester).await.unwrap();
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    for (customer, domain) in [(brightfield, "brightfield.test"), (oakmont, "oakmont.test")] {
        crate::customers::add_domain(db, customer, domain, &CustomerAccess::All)
            .await
            .unwrap();
    }
    departed(db, brightfield, "ada@brightfield.test").await;
    departed(db, oakmont, "otto@oakmont.test").await;
    departed(db, brightfield, "cleo@oakmont.test").await;
    let [
        from_ada,
        from_otto,
        from_cleo,
        from_bea,
        from_someone,
        unreadable,
    ] = {
        let mut messages = [Uuid::nil(); 6];
        for (message, sender) in messages.iter_mut().zip(EVERY_SENDER) {
            *message = testing::inbox_message(db, sender).await;
        }
        messages
    };
    testing::requester(db, brightfield, "bea@brightfield.test").await;
    let brightfield_only = CustomerAccess::Only(vec![brightfield]);
    let sorter = [Permission::SortInbox];
    Desk {
        brightfield,
        oakmont,
        brightfield_ticket: testing::ticket(db, brightfield, None, "<b@brightfield.test>").await,
        oakmont_ticket: testing::ticket(db, oakmont, None, "<o@oakmont.test>").await,
        from_ada,
        from_otto,
        from_cleo,
        from_bea,
        from_someone,
        unreadable,
        lena: agent_with(db, "lena@northgate.test", &sorter, &brightfield_only).await,
        ines: agent_with(
            db,
            "ines@northgate.test",
            &sorter,
            &CustomerAccess::Only(vec![brightfield, oakmont]),
        )
        .await,
        nadia: agent_with(
            db,
            "nadia@northgate.test",
            &sorter,
            &CustomerAccess::Only(vec![]),
        )
        .await,
        rita: agent_with(db, "rita@northgate.test", &[], &brightfield_only).await,
        omar: agent_with(db, "omar@northgate.test", &sorter, &CustomerAccess::All).await,
    }
}

/// The senders of the messages in `api`'s inbox, in its order; their number is the count the
/// navigation shows.
async fn senders(api: &Client) -> Vec<String> {
    let inbox = api.get("/api/inbox").await;
    inbox
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["from_address"].as_str().unwrap().to_owned())
        .collect()
}

/// A limited agent's inbox, and so its count, holds only the messages of a departed requester of
/// their customers; an agent with access to all customers sees every message, with the same
/// fields. Reading needs no permission, sorting does.
#[sqlx::test]
async fn a_limited_agent_s_inbox_holds_only_the_messages_attributed_to_their_customers(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(senders(&desk.lena).await, ["ada@brightfield.test"]);
    assert_eq!(senders(&desk.rita).await, ["ada@brightfield.test"]);
    assert_eq!(
        senders(&desk.ines).await,
        ["ada@brightfield.test", "otto@oakmont.test"]
    );
    assert!(senders(&desk.nadia).await.is_empty());
    assert_eq!(senders(&desk.omar).await, EVERY_SENDER);
    for (agent, waiting) in [
        (&desk.lena, 1),
        (&desk.rita, 1),
        (&desk.ines, 2),
        (&desk.nadia, 0),
        (&desk.omar, 6),
    ] {
        assert_eq!(
            agent.get("/api/inbox/count").await,
            json!({"waiting": waiting, "near": 0, "past": 0})
        );
    }

    let everything = desk.omar.get("/api/inbox").await;
    assert_eq!(everything, Client::new(&db).await.get("/api/inbox").await);
    let departed_from: Vec<&Value> = everything
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["departed_from"])
        .collect();
    assert_eq!(
        departed_from,
        [
            &json!("Brightfield"),
            &json!("Oakmont"),
            &json!("Brightfield"),
            &Value::Null,
            &Value::Null,
            &Value::Null
        ]
    );
    assert_eq!(desk.lena.get("/api/inbox").await[0], everything[0]);
}

/// The address of a requester of an offboarded customer, at its domain or elsewhere, and an
/// address at its domain lead to that customer for certain: its limited agents see their messages,
/// until it is brought back. A sender who also leads to another customer is still attributed to
/// none.
#[sqlx::test]
async fn messages_of_an_offboarded_customer_are_attributed_to_it(db: PgPool) {
    let desk = desk(&db).await;
    let from_domain = testing::inbox_message(&db, "new.person@brightfield.test").await;
    // A requester of Brightfield at a domain registered on nobody: only their address leads there.
    testing::requester(&db, desk.brightfield, "bruno@mail.test").await;
    testing::inbox_message(&db, "bruno@mail.test").await;
    assert_eq!(senders(&desk.lena).await, ["ada@brightfield.test"]);
    let carla = agent_with(
        &db,
        "carla@northgate.test",
        &[Permission::SortInbox],
        &CustomerAccess::Only(vec![desk.oakmont]),
    )
    .await;
    crate::customers::offboard(&db, desk.brightfield)
        .await
        .unwrap();

    assert_eq!(
        senders(&desk.lena).await,
        [
            "ada@brightfield.test",
            "bea@brightfield.test",
            "new.person@brightfield.test",
            "bruno@mail.test"
        ]
    );
    assert_eq!(senders(&carla).await, ["otto@oakmont.test"]);
    assert_eq!(senders(&desk.omar).await.len(), EVERY_SENDER.len() + 2);
    let (status, _) = desk
        .lena
        .call("POST", &format!("/api/inbox/{from_domain}/discard"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    crate::customers::bring_back(&db, desk.brightfield)
        .await
        .unwrap();
    assert_eq!(senders(&desk.lena).await, ["ada@brightfield.test"]);
    let mut waiting = EVERY_SENDER.to_vec();
    waiting.push("bruno@mail.test");
    assert_eq!(senders(&desk.omar).await, waiting);
}

/// The ways of sorting an inbox message.
#[derive(Debug, Clone, Copy)]
enum Sorting {
    /// Opening a ticket of a customer for it.
    OpenTicket { customer: Uuid },
    /// Attaching it to a ticket.
    Attach { number: i64 },
    /// Discarding it.
    Discard,
}

impl Sorting {
    /// Sorts `message` as `api`; returns the answer.
    async fn take(self, api: &Client, message: Uuid) -> (StatusCode, Value) {
        let (path, body) = match self {
            Sorting::OpenTicket { customer } => ("ticket", Some(json!({"customer_id": customer}))),
            Sorting::Attach { number } => ("attach", Some(json!({"ticket_number": number}))),
            Sorting::Discard => ("discard", None),
        };
        api.call("POST", &format!("/api/inbox/{message}/{path}"), body)
            .await
    }
}

/// A message read alone, with its whole text, is for the agents whose inbox lists it, whether
/// their role sorts the inbox or not; any other is not found, as one that does not exist.
#[sqlx::test]
async fn a_message_is_read_alone_by_the_agents_whose_inbox_lists_it(db: PgPool) {
    let desk = desk(&db).await;
    let every_message = [
        desk.from_ada,
        desk.from_otto,
        desk.from_cleo,
        desk.from_bea,
        desk.from_someone,
        desk.unreadable,
    ];
    for (api, shown) in [
        (&desk.lena, &every_message[..1]),
        (&desk.rita, &every_message[..1]),
        (&desk.ines, &every_message[..2]),
        (&desk.nadia, &[]),
        (&desk.omar, &every_message[..]),
    ] {
        let read = async |message: Uuid| {
            api.call("GET", &format!("/api/inbox/{message}"), None)
                .await
        };
        let missing = read(Uuid::new_v4()).await;
        assert_eq!(missing.0, StatusCode::NOT_FOUND);
        for message in every_message {
            if shown.contains(&message) {
                let (status, whole) = read(message).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(whole["id"], json!(message));
                assert_eq!(whole["body_text"], "Hello.");
            } else {
                assert_eq!(read(message).await, missing);
            }
        }
    }
}

/// Only a message waiting in the inbox is read there: not one that left it, on a ticket or
/// discarded, nor one the help desk sent, whatever the agent's access.
#[sqlx::test]
async fn a_message_that_left_the_inbox_is_not_read_there(db: PgPool) {
    let desk = desk(&db).await;
    let dora = testing::requester(&db, desk.brightfield, "dora@brightfield.test").await;
    let ticket = testing::ticket(&db, desk.brightfield, Some(dora), "<d@brightfield.test>").await;
    crate::tickets::reply(
        &db,
        &crate::clock::Clock::system(),
        &testing::sender(),
        ticket,
        &crate::tickets::Reply {
            author: desk.omar.agent,
            body: "We are on it.",
            then: crate::tickets::TicketState::Waiting,
            works: true,
        },
        Some("dora@brightfield.test"),
    )
    .await
    .unwrap();
    let sent: Uuid = sqlx::query_scalar("SELECT id FROM messages WHERE direction = 'outbound'")
        .fetch_one(&db)
        .await
        .unwrap();
    let attach = Sorting::Attach {
        number: desk.brightfield_ticket,
    };
    let attached = attach.take(&desk.omar, desk.from_ada).await;
    assert_eq!(attached.0, StatusCode::NO_CONTENT);
    let discarded = Sorting::Discard.take(&desk.omar, desk.from_otto).await;
    assert_eq!(discarded.0, StatusCode::NO_CONTENT);
    for message in [sent, desk.from_ada, desk.from_otto] {
        for api in [&desk.omar, &desk.ines] {
            let (status, _) = api
                .call("GET", &format!("/api/inbox/{message}"), None)
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
    }
}

/// A message not shown to a limited agent, whether Oakmont's or from a sender that leads to no
/// customer for certain, is not found on every way of sorting it, with the very answer given for
/// a message that does not exist, whether their role sorts the inbox or not; it stays waiting.
#[sqlx::test]
async fn sorting_a_message_not_shown_is_not_found_as_one_that_does_not_exist(db: PgPool) {
    let desk = desk(&db).await;
    let sortings = [
        Sorting::OpenTicket {
            customer: desk.brightfield,
        },
        Sorting::Attach {
            number: desk.brightfield_ticket,
        },
        Sorting::Discard,
    ];
    let not_shown = [
        desk.from_otto,
        desk.from_cleo,
        desk.from_bea,
        desk.from_someone,
        desk.unreadable,
    ];
    for api in [&desk.lena, &desk.rita] {
        for sorting in sortings {
            let missing = sorting.take(api, Uuid::new_v4()).await;
            assert_eq!(missing.0, StatusCode::NOT_FOUND, "{sorting:?}");
            for message in not_shown {
                assert_eq!(
                    sorting.take(api, message).await,
                    missing,
                    "{sorting:?} {message}"
                );
            }
        }
    }
    let (status, _) = Sorting::Discard.take(&desk.nadia, desk.from_ada).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(senders(&desk.omar).await, EVERY_SENDER);
}

/// A message shown to a limited agent is sorted only towards their customers and their tickets:
/// another customer, or its ticket, is not found as one that does not exist, before the role's
/// refusal, and the message stays waiting. On Brightfield, a role that does not sort the inbox is
/// still refused as forbidden.
#[sqlx::test]
async fn sorting_towards_a_customer_or_ticket_outside_the_access_is_not_found(db: PgPool) {
    let desk = desk(&db).await;
    for api in [&desk.lena, &desk.rita] {
        for (outside, missing) in [
            (
                Sorting::OpenTicket {
                    customer: desk.oakmont,
                },
                Sorting::OpenTicket {
                    customer: Uuid::new_v4(),
                },
            ),
            (
                Sorting::Attach {
                    number: desk.oakmont_ticket,
                },
                Sorting::Attach { number: 999_999 },
            ),
        ] {
            let missing = missing.take(api, desk.from_ada).await;
            assert_eq!(missing.0, StatusCode::NOT_FOUND, "{outside:?}");
            assert_eq!(
                outside.take(api, desk.from_ada).await,
                missing,
                "{outside:?}"
            );
        }
    }
    for sorting in [
        Sorting::Attach {
            number: desk.brightfield_ticket,
        },
        Sorting::Discard,
    ] {
        let (status, _) = sorting.take(&desk.rita, desk.from_ada).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{sorting:?}");
    }
    assert_eq!(senders(&desk.omar).await, EVERY_SENDER);
}

/// A departed requester gets no ticket of the customer they left: Lena, limited to Brightfield,
/// sees Ada's message but cannot open a ticket of Brightfield for it, with the very refusal Omar,
/// with access to all customers, gets; the message stays waiting.
#[sqlx::test]
async fn a_departed_requester_s_message_opens_no_ticket_of_their_customer(db: PgPool) {
    let desk = desk(&db).await;
    let opening = Sorting::OpenTicket {
        customer: desk.brightfield,
    };
    let refused = (
        StatusCode::CONFLICT,
        json!({"error": "The address ada@brightfield.test belongs to a requester who has departed \
                         from Brightfield: bring them back from their page instead."}),
    );
    assert_eq!(opening.take(&desk.lena, desk.from_ada).await, refused);
    assert_eq!(opening.take(&desk.omar, desk.from_ada).await, refused);
    assert_eq!(senders(&desk.lena).await, ["ada@brightfield.test"]);
}

/// Within the access, sorting works as before: Lena attaches Ada's message to Brightfield's
/// ticket and discards Ada's next one, Ines opens a ticket of Brightfield for Otto's message, and
/// Omar, with access to all customers, sorts the messages nobody limited sees, towards Oakmont too.
#[sqlx::test]
async fn sorting_within_the_access_works_as_before(db: PgPool) {
    let desk = desk(&db).await;
    let ada_again = testing::inbox_message(&db, "ada@brightfield.test").await;
    let (status, json) = Sorting::Attach {
        number: desk.brightfield_ticket,
    }
    .take(&desk.lena, desk.from_ada)
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = Sorting::Discard.take(&desk.lena, ada_again).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, opened) = Sorting::OpenTicket {
        customer: desk.brightfield,
    }
    .take(&desk.ines, desk.from_otto)
    .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let ticket = desk
        .ines
        .get(&format!("/api/tickets/{}", opened["number"]))
        .await;
    assert_eq!(ticket["customer"]["name"], "Brightfield");
    assert_eq!(
        ticket["requester"]["addresses"],
        json!(["otto@oakmont.test"])
    );
    assert!(senders(&desk.lena).await.is_empty());
    assert!(senders(&desk.ines).await.is_empty());

    for (sorting, message, expected) in [
        (
            Sorting::OpenTicket {
                customer: desk.oakmont,
            },
            desk.from_cleo,
            StatusCode::CREATED,
        ),
        (
            Sorting::Attach {
                number: desk.oakmont_ticket,
            },
            desk.from_someone,
            StatusCode::NO_CONTENT,
        ),
        (Sorting::Discard, desk.unreadable, StatusCode::NO_CONTENT),
    ] {
        let (status, json) = sorting.take(&desk.omar, message).await;
        assert_eq!(status, expected, "{sorting:?}: {json}");
    }
    assert_eq!(senders(&desk.omar).await, ["bea@brightfield.test"]);
}

/// An open triage proposal of `addon` on `message`, with `action`; returns its id.
async fn triage_proposal(db: &PgPool, addon: Uuid, message: Uuid, action: Value) -> Uuid {
    let proposal = Uuid::new_v4();
    let mut content = json!({"kind": "triage"});
    content
        .as_object_mut()
        .unwrap()
        .extend(action.as_object().unwrap().clone());
    sqlx::query(
        "INSERT INTO proposals (id, addon_id, message_id, kind, content)
         VALUES ($1, $2, $3, 'triage', $4)",
    )
    .bind(proposal)
    .bind(addon)
    .bind(message)
    .bind(content)
    .execute(db)
    .await
    .unwrap();
    proposal
}

/// Accepting a proposal sorts the message as the agent would by hand: a limited agent does not
/// sort a message not shown to them, nor towards a customer or a ticket outside their access,
/// the proposal being not shown to them and so not found, while an agent with access to all
/// customers accepts every proposal.
#[sqlx::test]
async fn accepting_a_proposal_sorts_only_within_the_access(db: PgPool) {
    let desk = desk(&db).await;
    let ada_again = testing::inbox_message(&db, "ada@brightfield.test").await;
    let assistant = crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &[], &[])
        .await
        .unwrap()
        .id;
    let mut proposals = Vec::new();
    for (message, action) in [
        (
            desk.from_someone,
            json!({"action": "open_ticket", "customer_id": desk.brightfield}),
        ),
        (
            desk.from_ada,
            json!({"action": "open_ticket", "customer_id": desk.oakmont}),
        ),
        (
            ada_again,
            json!({"action": "attach", "ticket_number": desk.oakmont_ticket}),
        ),
    ] {
        proposals.push(triage_proposal(&db, assistant, message, action).await);
    }
    let accept = |proposal: Uuid| format!("/api/proposals/{proposal}/accept");

    for &proposal in &proposals {
        let (status, json) = desk.lena.call("POST", &accept(proposal), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
        assert_eq!(json["error"], "Proposal not found.");
    }
    assert_eq!(senders(&desk.lena).await, ["ada@brightfield.test"; 2]);
    assert_eq!(senders(&desk.omar).await.len(), EVERY_SENDER.len() + 1);

    for proposal in proposals {
        let (status, json) = desk.omar.call("POST", &accept(proposal), None).await;
        assert_eq!(status, StatusCode::OK, "{json}");
    }
}

/// A message from an unknown sender at a domain of a customer offboarded since is shown to the
/// limited agents of that customer, but opening a ticket of another customer for it, by hand or by
/// accepting a proposal, would register the sender's address there: Ines, limited to both, is
/// refused and the message stays waiting, while Omar, with access to all customers, opens it.
#[sqlx::test]
async fn a_ticket_from_the_inbox_registers_a_new_address_only_at_the_customer_s_domains(
    db: PgPool,
) {
    let desk = desk(&db).await;
    let from_new = testing::inbox_message(&db, "new@oakmont.test").await;
    crate::customers::offboard(&db, desk.oakmont).await.unwrap();
    let assistant = crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &[], &[])
        .await
        .unwrap()
        .id;
    let proposal = triage_proposal(
        &db,
        assistant,
        from_new,
        json!({"action": "open_ticket", "customer_id": desk.brightfield}),
    )
    .await;
    let waiting = senders(&desk.ines).await;
    assert!(waiting.contains(&"new@oakmont.test".to_owned()));

    let opening = Sorting::OpenTicket {
        customer: desk.brightfield,
    };
    assert_eq!(opening.take(&desk.ines, from_new).await, address_refused());
    assert_eq!(
        desk.ines
            .call("POST", &format!("/api/proposals/{proposal}/accept"), None)
            .await,
        address_refused()
    );
    assert_eq!(senders(&desk.ines).await, waiting);

    let (status, json) = opening.take(&desk.omar, from_new).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}

/// Whether `api` is offered to open a ticket from `message`, which the inbox and the message read
/// alone say alike.
async fn offered(api: &Client, message: Uuid) -> bool {
    let alone = api.get(&format!("/api/inbox/{message}")).await;
    let inbox = api.get("/api/inbox").await;
    let listed = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(message))
        .unwrap();
    let field = "opening_needs_all_customers";
    assert_eq!(listed[field], alone[field]);
    !alone[field].as_bool().unwrap()
}

/// Opens a ticket of `customer` from `message` as `api`; returns the answer.
async fn open(api: &Client, message: Uuid, customer: Uuid) -> (StatusCode, Value) {
    Sorting::OpenTicket { customer }.take(api, message).await
}

/// The refusal, by a rule, that starts with `why`, which is not the one of the address.
fn assert_refused_for(answer: &(StatusCode, Value), why: &str) {
    let (status, json) = answer;
    assert_eq!(*status, StatusCode::CONFLICT, "{json}");
    assert!(json["error"].as_str().unwrap().starts_with(why), "{json}");
    assert!(json["code"].is_null(), "{json}");
}

/// A sender nobody knows, at the domain of an offboarded customer: Ines, limited to it and to
/// Brightfield, and Lena, once no customer is left to her to open tickets for, are not offered to
/// open a ticket, which is refused; Omar, with access to all customers, is, and opens it.
#[sqlx::test]
async fn a_ticket_only_agents_with_access_to_all_customers_open_is_offered_only_to_them(
    db: PgPool,
) {
    let desk = desk(&db).await;
    let from_new = testing::inbox_message(&db, "new@oakmont.test").await;
    crate::customers::offboard(&db, desk.oakmont).await.unwrap();
    assert!(!offered(&desk.ines, from_new).await);
    let refused = open(&desk.ines, from_new, desk.brightfield).await;
    assert_eq!(refused, address_refused());
    assert!(offered(&desk.omar, from_new).await);
    let (status, json) = open(&desk.omar, from_new, desk.brightfield).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");

    let from_newer = testing::inbox_message(&db, "newer@brightfield.test").await;
    crate::customers::offboard(&db, desk.brightfield)
        .await
        .unwrap();
    assert!(!offered(&desk.lena, from_newer).await);
    assert_refused_for(
        &open(&desk.lena, from_newer, desk.brightfield).await,
        "The customer is offboarded",
    );
    let harbor = testing::customer(&db, "Harbor Lane").await;
    assert!(offered(&desk.omar, from_newer).await);
    let (status, json) = open(&desk.omar, from_newer, harbor).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}

/// A sender somebody knows is offered to everyone who sees the message. A departed requester's
/// address passes to another customer: Ines opens the ticket, as Omar does. Where the ticket has
/// to wait for something else, the refusal says what, the same to Omar: for the customer the
/// requester left, the only one Lena has, and for a requester of an offboarded customer, also when
/// Lena has no customer left to open tickets for.
#[sqlx::test]
async fn a_ticket_from_a_known_sender_is_offered_and_refused_with_its_own_reason(db: PgPool) {
    let desk = desk(&db).await;
    for api in [&desk.lena, &desk.omar] {
        assert!(offered(api, desk.from_ada).await);
        assert_refused_for(
            &open(api, desk.from_ada, desk.brightfield).await,
            "The address ada@brightfield.test belongs to a requester who has departed",
        );
    }
    for (api, message, customer) in [
        (&desk.ines, desk.from_ada, desk.oakmont),
        (&desk.omar, desk.from_otto, desk.brightfield),
    ] {
        assert!(offered(api, message).await);
        let (status, json) = open(api, message, customer).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
    }

    testing::requester(&db, desk.oakmont, "olga@oakmont.test").await;
    let from_olga = testing::inbox_message(&db, "olga@oakmont.test").await;
    crate::customers::offboard(&db, desk.oakmont).await.unwrap();
    for api in [&desk.ines, &desk.omar] {
        assert!(offered(api, from_olga).await);
        assert_refused_for(
            &open(api, from_olga, desk.brightfield).await,
            "The address olga@oakmont.test already belongs to a requester of Oakmont",
        );
        assert_refused_for(
            &open(api, from_olga, desk.oakmont).await,
            "The customer is offboarded",
        );
    }

    crate::customers::offboard(&db, desk.brightfield)
        .await
        .unwrap();
    assert!(offered(&desk.lena, desk.from_bea).await);
    assert_refused_for(
        &open(&desk.lena, desk.from_bea, desk.brightfield).await,
        "The customer is offboarded",
    );
}

/// A new sender at a mail domain of a customer who is not offboarded, whose message waits when it
/// is automatic, and a message without a readable sender are for agents with access to all
/// customers, who are offered to open a ticket and open it: a limited agent is not shown them.
#[sqlx::test]
async fn messages_only_agents_with_access_to_all_customers_see_are_offered_to_them(db: PgPool) {
    let desk = desk(&db).await;
    let from_new = testing::inbox_message(&db, "new@brightfield.test").await;
    let limited = senders(&desk.ines).await;
    assert!(!limited.contains(&"new@brightfield.test".to_owned()));
    for message in [from_new, desk.unreadable, desk.from_someone, desk.from_cleo] {
        assert!(offered(&desk.omar, message).await);
        let (status, json) = open(&desk.omar, message, desk.oakmont).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
    }
}

/// On a message Ines is not offered to open a ticket from, a proposal that opens one is refused,
/// and one that attaches the message to a ticket is accepted; so are attaching and discarding by
/// hand.
#[sqlx::test]
async fn a_message_not_offered_is_still_attached_and_discarded(db: PgPool) {
    let desk = desk(&db).await;
    let mut messages = Vec::new();
    for sender in ["one", "two", "three"] {
        messages.push(testing::inbox_message(&db, &format!("{sender}@oakmont.test")).await);
    }
    crate::customers::offboard(&db, desk.oakmont).await.unwrap();
    for &message in &messages {
        assert!(!offered(&desk.ines, message).await);
    }
    let assistant = testing::addon(&db, "assistant").await.id;
    let accept = |proposal: Uuid| format!("/api/proposals/{proposal}/accept");

    let opening = json!({"action": "open_ticket", "customer_id": desk.brightfield});
    let opening = triage_proposal(&db, assistant, messages[0], opening).await;
    let refused = desk.ines.call("POST", &accept(opening), None).await;
    assert_eq!(refused, address_refused());
    let attaching = json!({"action": "attach", "ticket_number": desk.brightfield_ticket});
    let attaching = triage_proposal(&db, assistant, messages[1], attaching).await;
    let (status, json) = desk.ines.call("POST", &accept(attaching), None).await;
    assert_eq!(status, StatusCode::OK, "{json}");

    let attach = Sorting::Attach {
        number: desk.brightfield_ticket,
    };
    for (sorting, message) in [(attach, messages[0]), (Sorting::Discard, messages[2])] {
        let (status, json) = sorting.take(&desk.ines, message).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{sorting:?}: {json}");
    }
}
