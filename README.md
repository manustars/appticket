# appticket

> Provisional name.

A help desk for organizations that give IT assistance to their customers: it turns incoming e-mail
into tickets, knows each customer's sites, people and assets, and gives requesters a portal. Extra
features ship as add-ons, separate programs that the core switches on and off: an AI assistant
that reads each mail and proposes what to do with it, and connections to Zabbix and MeshCentral.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/tickets-dark.webp">
  <img src="docs/images/tickets-light.webp" width="100%"
       alt="The agents' bench: on the left the queue of tickets waiting for the help desk, with their priorities and deadlines; in the middle a ticket about a printer, with the requester's e-mail and the agent's reply; on the right its requester, asset, services and details.">
</picture>

**Status:** early development, installable. Each
[release](https://github.com/manustars/appticket/releases) publishes the container images, the
Helm chart and an archive for Compose; the
[latest release](https://github.com/manustars/appticket/releases/latest) is the one to install,
and its notes say what an upgrade to it needs.

## What it does

**Mail becomes tickets.** The core reads a mailbox over IMAP. A message from a customer's
requester, or from an address at one of the customer's mail domains, opens a ticket; an answer
joins the ticket it answers; a message from a sender nobody knows waits in the inbox, where an
agent opens a ticket from it, attaches it to one or discards it. Agents reply from the ticket and
the reply leaves as e-mail, tried again when the mail server does not take it. Out-of-office
replies and other automatic messages are kept without reopening a ticket or opening one.

**Tickets carry what the work needs.** A state (open, waiting, resolved, closed), a priority, an
assignee, one topic from a translated list, internal notes beside the conversation, and links to
the assets and the services they are about. A ticket waits only for a reason and is closed only
once it is resolved, with its solution written; each keeps the history of who changed what. One
failure that affects several customers is a parent ticket, with each customer's ticket attached to
it.

**SLAs with their own working hours.** The help desk defines its SLAs: when it works, which days it
is closed, and for each priority how soon it replies and how soon it solves. A customer has one of
them or none. The queue shows which tickets are near a deadline or past it, and the time to solve
stops while a ticket waits.

**Statistics to work with.** Tickets opened and resolved, times, deadlines met and missed, by
customer, topic, priority and origin, over any period, exported to CSV or PDF; a report for one
customer names no agent. Figures per agent are off until the help desk turns them on.

**Customers are more than a name.** Each has its sites, its requesters, its mail domains and the
names it goes by in other systems. Customers, sites, requesters and assets come in from
[CSV files](docs/importing.md) as well as by hand. What the help desk provides to several
customers, such as hosted mail or a backup, is a service, with the customers that use it.

**An asset catalog of its own.** The core keeps each asset's kind, site and holder without any
add-on. Add-ons feed the catalog from the systems that already know the devices, show their live
details beside the asset, say which have a problem, and open a remote session on one from its
page.

**A portal for requesters.** Requesters sign in with a link sent to their address, or through an
identity provider, to open tickets, follow them and answer. A key requester sees the tickets of
the whole customer.

**Access by role and by customer.** Agents sign in with a password or through OpenID Connect.
The help desk defines its roles from the product's permissions, and an agent can be limited to
some customers. The UI is in English and Italian, light and dark.

## A look at it

The statistics of the last thirty days, compared with the thirty before.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/statistics-dark.webp">
  <img src="docs/images/statistics-light.webp" width="100%"
       alt="The statistics: tickets opened and resolved, median times to the first response and to the solution, tickets open and at risk now, and a chart of the tickets opened and resolved each day.">
</picture>

The inbox: messages whose sender nobody knows wait for an agent.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/inbox-dark.webp">
  <img src="docs/images/inbox-light.webp" width="100%"
       alt="The inbox with two waiting messages, each with the actions Open a ticket, Attach to a ticket and Discard.">
</picture>

The portal, as a key requester sees it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/portal-dark.webp">
  <img src="docs/images/portal-light.webp" width="100%"
       alt="The requesters' portal: on the left the tickets of the requester's customer, with who opened each, its topic, state and last change; on the right the conversation of the one that is open.">
</picture>

The screens are those of version 0.14.0, with invented data.

## Add-ons

| Add-on | What it adds |
|---|---|
| [Assistant](addons/assistant/README.md) | Reads incoming messages with a language model and proposes what to do: a ticket for a message in the inbox, a priority, a topic, the assets and services involved, a draft reply. It never acts by itself: an agent accepts, edits or discards each proposal. The model is a hosted one (Anthropic, OpenAI and others) or one you run, through Ollama or any OpenAI-compatible server. |
| [Zabbix](addons/zabbix/README.md) | Brings the hosts a Zabbix monitors into the catalog as the customers' assets, with their live details and states, and opens tickets from Zabbix's alerts by rules the help desk writes. |
| [MeshCentral](addons/meshcentral/README.md) | Brings the devices of a MeshCentral server into the catalog, with their live details and states, and opens Desktop, Terminal and Files on a device from the help desk. |

An add-on talks to the core in JSON over HTTP: [the contract](sdk/README.md) says how, and
`sdk/rust` is the library the three above are built on. The SDK is Apache-2.0, so an add-on can
carry any license.

## How it is built

```mermaid
flowchart LR
  mail["Mail server<br>IMAP and SMTP"] <--> core
  agents["Agents' UI"] --> core
  portal["Requesters' portal"] --> core
  core["Core<br>REST API"] --> db[("PostgreSQL")]
  core <-->|"events, actions, reads"| assistant["Assistant"]
  core <--> zabbix["Zabbix add-on"]
  core <--> meshcentral["MeshCentral add-on"]
  assistant --> model["Language model"]
  zabbix <--> z["Zabbix"]
  meshcentral <--> m["MeshCentral"]
```

The core is written in Rust (Tokio, axum, sqlx) on PostgreSQL; the UI is TypeScript (React, Vite)
over a REST API described by an [OpenAPI specification](web/openapi.json). There is no message
broker: the core stores the events for add-ons and delivers them with retries. The reasons are in
the [decision records](docs/adr/), the words in the [glossary](GLOSSARY.md), and the rules the
data keeps in [the domain rules](docs/domain-rules.md).

## Installing

[Deploying the help desk](docs/deploy.md) is where to start: it describes what a release
publishes and what to do once the help desk runs, and leads to the two ways to install it,
[on Kubernetes](docs/kubernetes.md) with the Helm chart and [with Compose](docs/compose.md) on a
single host. Once it runs, [Importing customers, sites, requesters and assets](docs/importing.md)
brings its customers in from CSV files. The guides on `main` may describe what no release has
yet: read them as the version you install has them, at its tag,
`https://github.com/manustars/appticket/tree/v<version>/docs`, which a release's page links and
the [tags](https://github.com/manustars/appticket/tags) list.
The Kubernetes and Compose guides are there from 0.4.0; earlier versions have only
`docs/deploy.md`.

The images are published for amd64 and arm64. The database is a PostgreSQL the install runs
itself, a cluster through CloudNativePG (on Kubernetes), or
[one of your own](docs/external-database.md).

## Documentation

The [documentation site](https://manustars.github.io/appticket/) has these pages, local
development apart, as the latest release has them, with a search.

| | |
|---|---|
| [Guide for agents and administrators](docs/guide/README.md) | The inbox, tickets, customers and assets, SLAs, statistics, administration |
| [Deploying the help desk](docs/deploy.md) | What a release publishes, the first steps, mail, sessions, the portal, identity providers, the add-ons |
| [Installing on Kubernetes](docs/kubernetes.md) | The Helm chart: database modes, Secrets, backups, upgrades |
| [Installing with Compose](docs/compose.md) | A single host: install, HTTPS, backups, upgrades, restore |
| [A PostgreSQL database of your own](docs/external-database.md) | What the DBA creates, how the core connects, secrets from files |
| [Importing](docs/importing.md) | Customers, sites, requesters and assets from CSV files |
| [Upgrading](docs/upgrading.md) | What changes with each version, also for scripts that use the API |
| [Add-on contract](sdk/README.md) | Registering an add-on, events, the core's API for add-ons, live details |
| [Local development](docs/development.md) | Running the core, the UI and the add-ons on a development machine, and the tests |

## Developing

[Local development](docs/development.md) sets up PostgreSQL and a test mail server in containers
and runs the core and the UI from the sources. Work is tracked in the
[issues](https://github.com/manustars/appticket/issues). English is the language of the code and
the docs, and the source language of the UI.

## License

- Core and add-ons: [GNU AGPL-3.0](LICENSE).
- SDK (`sdk/`): [Apache-2.0](sdk/LICENSE), so add-ons built with it can use any license.
