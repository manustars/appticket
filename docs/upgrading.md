# Upgrading

What changes with each version for the help desk, for its agents and for scripts of yours that use the
API, from 0.14.0 on. The steps are in each install's guide: [on Kubernetes](kubernetes.md#upgrades),
[with Compose](compose.md#upgrades). For earlier versions, read the notes of each
[release](https://github.com/manustars/appticket/releases).

Take a backup of the database before every upgrade. A version applies its migrations as it starts, and
the one before may not run on the database they leave: going back then means restoring the backup.

## 0.14.0

A new look, SLAs, waiting reasons, solutions and statistics.

### Before

- **Back up the database.** The migrations write every ticket: on a large installation the first start
  takes longer, with the tickets locked meanwhile. 0.13.0 does not run on the upgraded database.
- **Check the outgoing mail.** The help desk counts as sending mail when `HD_MAIL_FROM` is set. With it
  and without `HD_SMTP_URL`, replies wait in the outbox, those that resolve a ticket included, and
  requesters receive nothing: set both, or neither.
- **Check the roles.** Where the help desk sends mail, resolving a ticket with a requester sends a reply,
  so it takes the permission to reply to requesters (`tickets.reply`) beside the one to work tickets
  (`tickets.work`). Give the first to the roles that resolve tickets and lack it.
- **Change the scripts** that resolve, close or put tickets in Waiting ([below](#scripts-that-use-the-api)).
- **Check the clocks.** The instants of tickets now come from the clock of the machine the core runs on,
  no longer from the database's: keep both set by the network.
- Upgrade the add-ons together with the core. A page left open across the upgrade needs a reload.

### What the upgrade does

- It makes no SLA and sets no inbox time limit, so nothing has a deadline until the help desk makes the
  first SLA. The tickets there stay without one, also when their customer gets an SLA, until they move to
  another customer. Every customer starts on the default SLA. Only the Administrator manages SLAs
  (`slas.manage`) until a role is given the permission. The country starts at Italy and the time zone at
  `Europe/Rome`: check them in Administration, SLA.
- Every ticket then waiting waits for the customer, which its requester reads in the portal.
- No ticket changes for the rule on solutions: those closed or resolved before stay so. Once mail is set
  up on a help desk that sent none, the tickets resolved before stay so too, their notes are never sent,
  and a ticket with a requester is resolved with a reply.
- The history of tickets is filled with the changes of state recorded since the help desk ran release
  0.5.0. Earlier ones, and every change of priority or of assignee and every move to another customer
  made before the upgrade, were never recorded: they stay unknown. The history of a ticket without
  recorded changes is empty until it changes again, and the statistics say from which day they are
  complete.
- Every agent who can read a ticket reads in its history which agent had it and when, whether or not
  figures per agent are on: consider it with what the help desk tells its agents.
- It makes the role `Supervisor`, unless a role of that name, in whatever case, exists already, which
  stays as it is. It gives the role to no agent, and the permission to see the figures of other agents
  (`agents.view_figures`) to no role there before. No later start makes the role again. Figures per agent
  are off.
- The core keeps when each inbox message was sorted, whether it opened a ticket, was attached to one or
  was discarded, and by when it should have been. For messages sorted before the upgrade it fills in when
  and how only where the database tells: for those discarded, and for those sorted by accepting a
  proposal, not for one a ticket was opened from, or attached to one, by hand.

### Scripts that use the API

A refusal is a 409 with the `code` given here.

- **Resolving takes the solution.** For a ticket with a requester, `POST /api/tickets/{number}/replies`
  with `{"body": "…", "then": "resolved"}`. For one without, `POST /api/tickets/{number}/notes` with
  `{"body": "…", "resolve": true}`. `PUT /api/tickets/{number}/state` with `resolved` is refused
  (`solution_missing`), as is an empty text; on a ticket already resolved it still changes nothing.
- **Only a resolved ticket is closed.** Closing an open or a waiting one is refused
  (`ticket_not_resolved`): resolve it first.
- **Waiting takes a reason.** `PUT /api/tickets/{number}/state` with `waiting` has to give a
  `waiting_reason` and, for an agreed intervention, an `agreed_date`. A script that changes only the
  reason or the date sends `"only_if_waiting": true` too, as the bench does: if the ticket waits no
  longer, because a message reopened it meanwhile for instance, it is left as it is and the answer is a
  refusal (`ticket_not_waiting`). Without it the ticket is put back in Waiting.
- **Without `HD_MAIL_FROM`** every ticket is resolved with an internal note, as one without a requester:
  the same call, and no permission to reply. A reply is refused (`mail_not_configured`). `can_send_mail`
  in `GET /api/tickets/{number}` says whether the help desk sends mail.
- **Resolving the children of a parent**, `POST /api/tickets/{number}/resolve-children`, sends its `body`
  to the children's requesters, and is refused in the same way while the help desk sends no mail. Then
  `"as_note": true` leaves it as an internal note on each child, and writes to nobody; while the help desk
  sends mail that is refused (`mail_configured`). So a script never takes the one for the other.
- **Deadlines:** a ticket, alone and in the list, gives its SLA and every deadline, with where each stands,
  how much of its time is left and which is the nearest. `at_risk=true` narrows the ticket list to those at
  risk or with a deadline missed and not ended, and `GET /api/tickets/at-risk-count` counts them.
  `agreed_date_reached` is `today`, `passed` or null. Requesters and add-ons get neither the SLA nor the
  deadlines.
- **New reads:** `/api/tickets/{number}/history`, `/api/slas`, `/api/sla-settings`,
  `/api/inbox-time-limit`, `GET /api/figures-per-agent`. Every agent reads them. The
  [OpenAPI specification](../web/openapi.json) has them all.

Add-ons are not concerned by the rules on solutions and waiting: they go on resolving the tickets they
opened without a text, and never put a ticket in Waiting. `ticket.state_changed` carries `waiting_reason`
and `agreed_date` when the new state is Waiting; in the Rust SDK, `TicketStateChanged` has two more fields,
which code that builds one by hand has to give.
