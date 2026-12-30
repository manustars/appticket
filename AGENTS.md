# Working on appticket

## Settled decisions

- **Public repository.** Core and add-ons are AGPL-3.0 (`LICENSE`); the SDK is Apache-2.0
  (`sdk/LICENSE`) so that add-ons can carry any license.
- **English is the language of the project:** code, identifiers, database objects, API routes,
  docs, commit messages. English is also the source locale of the UI; Italian is a translation.
  UI strings live in `web/src/i18n/locales/<language>.json`; `en.json` is the source, and the
  build fails when another language misses a key or changes a placeholder (`web/src/i18n/README.md`).
- **The product name is provisional.** It lives in one configurable place and stays out of
  identifiers: environment variables, cookies, headers and package names use the neutral prefix
  `hd` (`HD_…`, `hd_session`, `hd-core`).
  The SDK is published to crates.io or npm only once the name is final.
- **CI runs on GitHub-hosted runners** (`ubuntu-latest`).
- **Domain language** is in `GLOSSARY.md`, the rules the schema must respect in
  `docs/domain-rules.md`, and decisions with their reasons in `docs/adr/`. Use the glossary's terms
  in code, docs and UI source strings.
- **A ticket refers to assets in a catalog the core owns,** with what the help desk needs without
  add-ons (kind, site, holder); add-ons feed it and supply live details
  ([ADR 0002](docs/adr/0002-core-owns-the-asset-catalog.md)). What the help desk provides to
  several customers is a service, not an asset
  ([ADR 0003](docs/adr/0003-services-are-not-assets.md)).
- **Stack:** Rust core (Tokio, axum, sqlx) on PostgreSQL, TypeScript UI (React, Vite) over a REST
  API described by a generated OpenAPI specification, mail read over IMAP
  ([ADR 0004](docs/adr/0004-technology-stack.md)).
- **Core and add-ons talk JSON over HTTP:** events stored by the core and delivered with retries,
  actions through the core's API, reads with a short timeout; no message broker
  ([ADR 0005](docs/adr/0005-add-on-communication.md)).
- **Add-ons** live in `addons/` (the Assistant: [ADR 0006](docs/adr/0006-assistant.md)) and are
  built on the Rust SDK in `sdk/rust`; their contract with the core is `sdk/README.md`.
  Monitoring add-ons open tickets by explicit rules, while the Assistant only proposes
  ([ADR 0010](docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md)). The
  workspace has several binaries: run the core with `cargo run -p hd-core -- …`.
- **Agents have one role each;** the product defines the permissions, the help desk the roles,
  and every request that changes something checks its permission
  ([ADR 0007](docs/adr/0007-roles-and-permissions.md)).
- **A customer has an SLA,** made by the help desk, with a first response time and a solution
  time per priority counted in the SLA's coverage; the timer starts again when the priority
  changes
  ([ADR 0019](docs/adr/0019-a-customer-has-an-sla-and-its-timer-starts-again-when-the-priority-changes.md)).
  A ticket waits only for a stated reason, which is what stops the timer, and the core keeps each
  ticket's history
  ([ADR 0020](docs/adr/0020-waiting-needs-a-reason-and-the-core-keeps-each-ticket-s-history.md)).
- **Every agent reads statistics** within their customer access; figures per agent are off until
  the help desk turns them on
  ([ADR 0021](docs/adr/0021-figures-per-agent-are-off-until-the-help-desk-turns-them-on.md)).
- **Installs** use the Helm chart or Compose, with the database standalone (the default),
  through CloudNativePG (chart only) or external
  ([ADR 0009](docs/adr/0009-two-ways-to-install-three-ways-to-get-the-database.md)).
- **The guide for agents and administrators** is `docs/guide/`, a page per task: a change of what
  they see or do updates its page, and what an upgrade changes, also for scripts that use the API,
  goes in `docs/upgrading.md`; `docs/deploy.md` is for installing and configuring only. The site in
  `site/` (Starlight) is made from the repository's Markdown files, which stay where they are:
  `site/settings.mjs` lists its pages.
- **Local development** runs PostgreSQL and a test mail server (GreenMail) in containers with
  Podman. Agents sign in with e-mail and password managed by the core; OpenID Connect and LDAP
  are planned, with the identity provider authenticating and the product authorizing
  ([ADR 0008](docs/adr/0008-identity-providers-authenticate-the-product-authorizes.md)).

## Clean repository

Every file, file name and commit message is original to this project. Test data uses the
documentation IP ranges (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`), reserved domains
(`example.com`, `.test`, `.invalid`) and invented names. Commits use the maintainer's GitHub
noreply address.

`scripts/scan-clean.sh` enforces this; the hooks in `.githooks/` run it on every commit, commit
message and push (enable them with `git config core.hooksPath .githooks`). When it reports a hit,
rewrite the content. Widening its allowlists is the maintainer's call.

## Agent skills

### Issue tracker

Issues live in GitHub Issues on this repository, handled with the `gh` CLI. See
`docs/agents/issue-tracker.md`.

### Triage labels

The five canonical roles use their default names (`needs-triage`, `needs-info`,
`ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md`, `docs/domain-rules.md` and `docs/adr/` at the repo root. See
`docs/agents/domain.md`.
