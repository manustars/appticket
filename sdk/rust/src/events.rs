//! Events the core sends to an add-on as `POST <url>/events`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::api::TicketState;

/// A message arrived and the core routed it to a ticket or to the inbox.
pub const MESSAGE_RECEIVED: &str = "message.received";
/// An agent opened a ticket, by hand or from an inbox message, or an add-on opened one.
pub const TICKET_OPENED: &str = "ticket.opened";
/// A ticket's state changed: who changed it, from which state to which.
pub const TICKET_STATE_CHANGED: &str = "ticket.state_changed";

/// Header carrying the event's id; the same on every retry. It is not signed: once the body is
/// verified, rely on [`Envelope::id`] instead.
pub const HEADER_EVENT_ID: &str = "hd-event-id";
/// Header carrying the seconds since the Unix epoch when the attempt was sent.
pub const HEADER_TIMESTAMP: &str = "hd-timestamp";
/// Header carrying `sha256=<hex>` of HMAC-SHA-256 over `<timestamp>.<raw body>`.
pub const HEADER_SIGNATURE: &str = "hd-signature";

/// The body of an event delivery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// The same on every retry: skip an id already handled.
    pub id: Uuid,
    pub kind: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default)]
    pub data: Value,
}

/// An event's data, typed by its kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    MessageReceived(MessageReceived),
    TicketOpened(TicketOpened),
    TicketStateChanged(TicketStateChanged),
    /// A kind this version of the SDK does not know; newer cores may send more kinds.
    Other {
        kind: String,
        data: Value,
    },
}

impl Envelope {
    /// The typed data. Fails when a known kind carries data of the wrong shape.
    pub fn event(&self) -> Result<Event, serde_json::Error> {
        Ok(match self.kind.as_str() {
            MESSAGE_RECEIVED => Event::MessageReceived(serde_json::from_value(self.data.clone())?),
            TICKET_OPENED => Event::TicketOpened(serde_json::from_value(self.data.clone())?),
            TICKET_STATE_CHANGED => {
                Event::TicketStateChanged(serde_json::from_value(self.data.clone())?)
            }
            _ => Event::Other {
                kind: self.kind.clone(),
                data: self.data.clone(),
            },
        })
    }
}

/// Data of `message.received`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageReceived {
    /// The message's id in the core.
    pub message_id: Uuid,
    /// The ticket it joined or opened, or `None` when it waits in the inbox.
    pub ticket_number: Option<i64>,
    pub from_address: String,
    #[serde(default)]
    pub from_name: Option<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_text: String,
    /// A mail system wrote it by itself, as an out-of-office reply. It opened no ticket and, if it
    /// joined one, changed nothing else there. False from a core older than this field, and in the
    /// events recorded before the core was upgraded.
    #[serde(default)]
    pub automatic: bool,
}

/// Data of `ticket.opened`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketOpened {
    pub ticket_number: i64,
}

/// Data of `ticket.state_changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketStateChanged {
    pub ticket_number: i64,
    /// The state the ticket left.
    pub old_state: TicketState,
    /// The state the ticket is in now; never the old one.
    pub new_state: TicketState,
    pub changed_by: StateChangedBy,
    /// Why the ticket waits, when the new state is [`TicketState::Waiting`]; `None` with any other,
    /// and from a core older than this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<WaitingReason>,
    /// The day the intervention the ticket waits for is agreed for, as year, month and day
    /// (`2027-06-29`), when the reason is [`WaitingReason::AgreedIntervention`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed_date: Option<String>,
    /// The add-on's ticket reference, when it opened it with one: what maps the
    /// change back to the problem the add-on opened the ticket for. Never another add-on's.
    #[serde(default)]
    pub reference: Option<String>,
}

/// Who or what changed a ticket's state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateChangedBy {
    /// An agent: by hand, with a reply, by attaching an inbox message to the ticket, or by
    /// resolving the children of a parent ticket.
    Agent { agent: Agent },
    /// A received message that joined the ticket and reopened it; `message.received` carries the
    /// same `message_id`. Its sender is not always the ticket's requester.
    Message { message_id: Uuid },
    /// An add-on, by name, that resolved a ticket it opened.
    Addon { addon: String },
    /// The product itself, with nobody asking: the ticket waited for an intervention agreed for a
    /// date, and returned to Open on that day.
    Product,
    /// A kind this version of the SDK does not know; newer cores may send more kinds.
    #[serde(other)]
    Other,
}

/// Why a ticket is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingReason {
    /// For the customer.
    Customer,
    /// For a supplier or another third party.
    ThirdParty,
    /// For an intervention agreed for a date.
    AgreedIntervention,
    /// A reason this version of the SDK does not know; newer cores may have more.
    #[serde(other)]
    Other,
}

/// An agent of the help desk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: Uuid,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_kinds_are_typed_and_others_kept() {
        let body = r#"{"id":"6f1c2c1e-8d2a-4c4f-9a43-0d5b8f6e2a10","kind":"message.received",
            "created_at":"2026-11-21T09:00:00Z","data":{"message_id":"0e7b6a52-5d0f-4d5e-8a8e-3f2b1c0d9e8f",
            "ticket_number":null,"from_address":"ada@brightfield.test","from_name":null,
            "subject":"PC will not start","body_text":"Black screen.","later":"ignored"}}"#;
        let envelope: Envelope = serde_json::from_str(body).unwrap();
        match envelope.event().unwrap() {
            Event::MessageReceived(m) => {
                assert_eq!(m.ticket_number, None);
                assert_eq!(m.from_address, "ada@brightfield.test");
                assert!(!m.automatic, "an event that does not say so");
            }
            other => panic!("{other:?}"),
        }
        let mut marked = envelope.clone();
        marked.data["automatic"] = Value::Bool(true);
        assert!(matches!(marked.event().unwrap(), Event::MessageReceived(m) if m.automatic));

        let opened = Envelope {
            kind: TICKET_OPENED.into(),
            data: serde_json::json!({"ticket_number": 7}),
            ..envelope.clone()
        };
        assert_eq!(
            opened.event().unwrap(),
            Event::TicketOpened(TicketOpened { ticket_number: 7 })
        );

        let future = Envelope {
            kind: "ticket.merged".into(),
            ..envelope
        };
        assert!(
            matches!(future.event().unwrap(), Event::Other { kind, .. } if kind == "ticket.merged")
        );
    }

    /// `ticket.state_changed` comes typed, with who changed it; a kind of changer this version
    /// does not know yet still reads.
    #[test]
    fn a_change_of_state_says_who_made_it() {
        let marco = Uuid::parse_str("2b9f3c6e-1d4a-4e8b-9c7d-5a6f0e1b2c3d").unwrap();
        let message = Uuid::parse_str("7c1d2e3f-4a5b-4c6d-8e9f-0a1b2c3d4e5f").unwrap();
        let changed = |changed_by: Value| Envelope {
            id: Uuid::nil(),
            kind: TICKET_STATE_CHANGED.into(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            data: serde_json::json!({"ticket_number": 42, "old_state": "waiting",
                "new_state": "open", "changed_by": changed_by}),
        };
        let event = |changed_by: StateChangedBy| {
            Event::TicketStateChanged(TicketStateChanged {
                ticket_number: 42,
                old_state: TicketState::Waiting,
                new_state: TicketState::Open,
                changed_by,
                waiting_reason: None,
                agreed_date: None,
                reference: None,
            })
        };

        assert_eq!(
            changed(serde_json::json!({"kind": "agent",
                "agent": {"id": marco, "name": "Marco Bellini"}}))
            .event()
            .unwrap(),
            event(StateChangedBy::Agent {
                agent: Agent {
                    id: marco,
                    name: "Marco Bellini".into()
                }
            })
        );
        assert_eq!(
            changed(serde_json::json!({"kind": "message", "message_id": message}))
                .event()
                .unwrap(),
            event(StateChangedBy::Message {
                message_id: message
            })
        );
        assert_eq!(
            changed(serde_json::json!({"kind": "addon", "addon": "watchtower"}))
                .event()
                .unwrap(),
            event(StateChangedBy::Addon {
                addon: "watchtower".into()
            })
        );
        assert_eq!(
            changed(serde_json::json!({"kind": "product"}))
                .event()
                .unwrap(),
            event(StateChangedBy::Product)
        );
        assert_eq!(
            changed(serde_json::json!({"kind": "schedule", "every": "night"}))
                .event()
                .unwrap(),
            event(StateChangedBy::Other)
        );
    }

    /// A change to Waiting says what the ticket waits for; a core older than that does not say, and
    /// a reason this version does not know still reads.
    #[test]
    fn a_change_to_waiting_says_why() {
        let changed = |fields: Value| {
            let mut data = serde_json::json!({"ticket_number": 42, "old_state": "open",
                "new_state": "waiting", "changed_by": {"kind": "message", "message_id": Uuid::nil()}});
            let fields = fields.as_object().unwrap().clone();
            data.as_object_mut().unwrap().extend(fields);
            let envelope = Envelope {
                id: Uuid::nil(),
                kind: TICKET_STATE_CHANGED.into(),
                created_at: OffsetDateTime::UNIX_EPOCH,
                data,
            };
            match envelope.event().unwrap() {
                Event::TicketStateChanged(changed) => (changed.waiting_reason, changed.agreed_date),
                other => panic!("{other:?}"),
            }
        };
        use WaitingReason::*;
        assert_eq!(changed(serde_json::json!({})), (None, None));
        for (written, reason) in [
            ("customer", Customer),
            ("third_party", ThirdParty),
            ("spare_part", Other),
        ] {
            let read = changed(serde_json::json!({"waiting_reason": written}));
            assert_eq!(read, (Some(reason), None));
        }
        assert_eq!(
            changed(serde_json::json!({"waiting_reason": "agreed_intervention",
                "agreed_date": "2027-06-29"})),
            (Some(AgreedIntervention), Some("2027-06-29".to_owned()))
        );
    }

    /// The add-on that opened the ticket with a reference gets it with each change of state.
    #[test]
    fn a_change_of_state_carries_the_addon_s_reference() {
        let mut envelope = Envelope {
            id: Uuid::nil(),
            kind: TICKET_STATE_CHANGED.into(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            data: serde_json::json!({"ticket_number": 42, "old_state": "open",
                "new_state": "resolved", "changed_by": {"kind": "addon", "addon": "watchtower"},
                "reference": "4711"}),
        };
        let reference = |envelope: &Envelope| match envelope.event().unwrap() {
            Event::TicketStateChanged(changed) => changed.reference,
            other => panic!("{other:?}"),
        };
        assert_eq!(reference(&envelope).as_deref(), Some("4711"));
        envelope.data.as_object_mut().unwrap().remove("reference");
        assert_eq!(reference(&envelope), None);
    }
}
