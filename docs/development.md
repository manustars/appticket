# Local development

## Prerequisites

- Rust (stable) and Node.js 24 with npm.
- Podman (or Docker) with compose, for PostgreSQL, the test mail server and the test identity
  provider.

## Services

```sh
podman machine start          # once per boot, on Windows and macOS
podman compose up -d          # PostgreSQL on 127.0.0.1:25432, GreenMail on 25025 (SMTP) / 25143 (IMAP),
                              # Keycloak on 25080
```

The host ports, here and in CI, are in the 25000s. From 32768 up Linux hands ports out to outgoing
connections, so that one a test wants is now and then taken; Windows often reserves ranges in the
3000s, and Kubernetes gives 30000 to 32767 to its Services. A new fixed port goes beside these:
`scripts/fixed-ports.sh`, which CI runs, fails on one from 32768 up. When a port here does not open
on Windows, `netsh int ipv4 show excludedportrange protocol=tcp` lists what it has reserved.

They were in the 55000s before, with the same last three digits. To move a checkout set up then,
write 25 for 55 at the start of the ports in `.env` and in `zabbix.toml` and `meshcentral.toml`, if
you have them, and run the commands that started the services again (`podman compose up -d`, those of
the profiles, `scripts/tls-test-database.sh`): the containers are made anew on the new ports, and
the development database keeps its data on its volume.

GreenMail is a mail server for tests only: it accepts any mail on its SMTP port and keeps it in the
mailbox `helpdesk@helpdesk.test` (login `helpdesk`, password `helpdesk`). Nothing leaves it.

Keycloak, on 127.0.0.1:25080, is a test identity provider for signing in through OpenID Connect.
It imports `dev/keycloak/helpdesk-realm.json` when it starts and keeps nothing: realm `helpdesk`,
client `hd-core` with the secret `dev-only-client-secret`, and the users `lena`, `otto`, `nadia`
and `piet` (password `<user>-dev-password`, addresses `@example.com`; Otto's is not verified).
Lena, Otto and Piet are in the group `helpdesk-agents`, which the client sends in the ID token's
`groups` claim; Nadia is not.
These are for development and CI only. `podman compose up -d keycloak` starts it alone.

A test Zabbix 7.0, for the Zabbix add-on, starts only with its profile, naming its three
services (database, server, frontend):

```sh
podman compose --profile zabbix up -d zabbix-db zabbix-server zabbix-web
```

Without the names, `up -d` would also start every service that has no profile, Keycloak included.
Its frontend and API are on 127.0.0.1:25180. At the first start the server sets up the database,
which takes a minute or two before the API answers. Sign in as `Admin` with the password `zabbix`.
Nothing is kept once the containers are removed with
`podman compose --profile zabbix rm -sfv zabbix-web zabbix-server zabbix-db` (not `down -v`, which
would also remove the help desk's own database volume).

A test MeshCentral 1.3.2, for the MeshCentral add-on, starts only with its profile too:

```sh
podman compose --profile meshcentral up -d meshcentral   # HTTPS on 127.0.0.1:25443
podman compose --profile meshcentral exec meshcentral \
  cat /opt/meshcentral/meshcentral-data/root-cert-public.crt > target/meshcentral-root.pem
```

Before the server starts, the one-shot container `meshcentral-accounts` creates its server
administrator `admin`, with the password `meshcentral-dev-admin`; the settings are in
`dev/meshcentral/config.json`. Besides the default domain, which the add-on works on, it has the
domains the add-on refuses, `paged` (`maxDeviceView`), `keyed` (`loginKey`) and `twofactor`
(`force2factor`), at `https://127.0.0.1:25443/<domain>/`, each with an account `hd-addon` of the
same password and no second factor. It also adds the devices with an agent that no command can
add, since only a MeshAgent makes them: those of `dev/meshcentral/seed.jq`, with the system info
their agents would have sent, such as serial numbers and hardware UUIDs, in the device group
*Seeded MeshAgent devices* of `admin`, by exporting the database, appending them and importing it
again (`--dbexport`, `jq`, `--dbimport`). They are never online. `meshcentral-accounts` makes each
set of accounts, and the seeded devices, once, with a marker file on the volume for each, the
latter holding the checksum of the `seed.jq` that seeded the volume; so on a volume made before
them, or seeded by another version of `seed.jq`, it adds them, or replaces them, the next time it
runs with the server stopped:
`podman compose --profile meshcentral stop meshcentral`, then
`podman compose --profile meshcentral run --rm meshcentral-accounts` and `up -d meshcentral`.
The server makes its own root certificate at the first start, and
its HTTPS certificate names `127.0.0.1`: verify TLS against that root, copied out as above, never
by turning verification off. Nothing is kept once the containers and the volume are removed with
`podman compose --profile meshcentral rm -sfv meshcentral meshcentral-accounts` and
`podman volume rm hd-dev_meshcentral-data`.

## Configuration

Create `.env` at the repository root (it is ignored by git):

```sh
HD_DATABASE_URL=postgres://hd:hd@127.0.0.1:25432/hd
# Used by the database tests (`#[sqlx::test]`); same server.
DATABASE_URL=postgres://hd:hd@127.0.0.1:25432/hd
HD_IMAP_URL=imap://helpdesk:helpdesk@127.0.0.1:25143/INBOX
HD_IMAP_POLL_SECONDS=5
# Replies: the address they come from, and the server that sends them.
HD_MAIL_FROM=helpdesk@helpdesk.test
HD_SMTP_URL=smtp://127.0.0.1:25025
```

Other variables: `HD_LISTEN` (default `127.0.0.1:8080`), `HD_MAIL_FROM_NAME` (default `Help desk`),
`HD_LOG` (a `tracing` filter, default `info,sqlx=warn`) and `HD_WEB_DIR` (the built UI, `web/dist`,
for the core to serve itself, as the container image does; in development Vite serves the UI).
`HD_MAIL_MAX_MESSAGE_BYTES` (default 26214400, 25 MiB) is the largest message read whole
([`deploy.md`](deploy.md#reading-the-mail)).
`HD_FRAME_ANCESTORS` (none by default) names the sites that may show the help desk in a frame
([`deploy.md`](deploy.md#showing-the-help-desk-inside-another-site)). The pages carry their content
security policy only when the core serves them: check a change to what they load with `npm run build`
and `HD_WEB_DIR`, not with Vite's development server.
`HD_SIGN_IN_FAILURES` (default 5), `HD_SIGN_IN_WINDOW_SECONDS` (default 900),
`HD_SIGN_IN_LINKS_PER_DOMAIN` (default 30) and `HD_TRUSTED_PROXIES` (none by default) set the
limits on failed sign-ins and on the portal's links per domain, and the reverse proxies
whose `X-Forwarded-For` is believed; Vite's development proxy is not one of them, so in
development every sign-in counts under `127.0.0.1`.
Production deployment: [`deploy.md`](deploy.md), on Kubernetes [`kubernetes.md`](kubernetes.md);
on a PostgreSQL database of your own:
[`external-database.md`](external-database.md).

Instead of `HD_DATABASE_URL`, the database can be given as separate parameters
([`external-database.md`](external-database.md#connecting)).

The database on `127.0.0.1` is reached as before, with TLS only if the server offers it; one on
another host is reached with verified TLS unless `HD_DATABASE_SSLMODE` says otherwise
([`external-database.md`](external-database.md#tls)).

Real mail servers need TLS:

- `HD_IMAP_URL=imaps://user:password@host/INBOX` (port 993 unless given);
- `HD_SMTP_URL=smtps://user:password@host` (port 465) or `smtp://user:password@host?tls=required`
  (STARTTLS, port 587).

Percent-encode `@`, `/` and `:` inside the user or password. Either URL can be read from a file
instead, with `HD_IMAP_URL_FILE` and `HD_SMTP_URL_FILE`, as every secret of the core. Certificates
are checked against the public web PKI; for servers with a private certificate authority, point
`HD_MAIL_CA_FILE` at a PEM file of that authority. Plain `imap://` and `smtp://` are accepted only
for a server on this machine, such as the test one.

To sign in through the test Keycloak, add (the redirect is registered for the core on 8080 and
for Vite on 5173):

```sh
HD_OIDC_ISSUER=http://127.0.0.1:25080/realms/helpdesk
HD_OIDC_CLIENT_ID=hd-core
HD_OIDC_CLIENT_SECRET=dev-only-client-secret
HD_OIDC_LABEL=Keycloak
HD_PUBLIC_URL=http://localhost:5173
```

and add an agent with a Keycloak user's address, such as `lena.marsh@example.com`; or add
`HD_OIDC_AUTHORIZED_GROUP=helpdesk-agents`, so that Lena, Otto and Piet become agents at their
first sign-in and Nadia is refused. Use the same
host for the browser as in `HD_PUBLIC_URL`. [`deploy.md`](deploy.md#signing-in-through-an-identity-provider)
explains how the sign-in finds the agent. With these settings, `cargo run -p hd-core -- sign-in
check` says whether Keycloak answers and accepts the client, `sign-in local off` leaves only the Keycloak button on the sign-in page, and `sign-in local on` brings the
password back.

The test Keycloak has a second realm, for requesters, which the portal can sign in through
(redirect registered for the core on 8080 and for Vite on 5173 as well):

```sh
HD_PORTAL_OIDC_ISSUER=http://127.0.0.1:25080/realms/requesters
HD_PORTAL_OIDC_CLIENT_ID=hd-portal
HD_PORTAL_OIDC_CLIENT_SECRET=dev-only-portal-client-secret
HD_PORTAL_OIDC_LABEL=Keycloak
```

Its users, each with the password `<user>-dev-password`, are `ada` (`ada@brightfield.test`), `eli`
(`eli.brook@oakmont.test`), `una` (`una.voss@brightfield.test`, not verified) and `rafe`
(`rafe.holt@example.com`). Give a customer the requester `ada@brightfield.test`, or register
`oakmont.test` on one, and they sign in at `/portal/`; Una and Rafe are refused, as anyone the
help desk does not recognise. Add `HD_PORTAL_OIDC_AUTHORIZED_GROUP=portal-requesters`, and only
Ada, who is in that group, signs in: Eli is refused. With these settings, `cargo run -p hd-core
-- sign-in email-link off` leaves only the Keycloak button on the portal's sign-in page, and
`sign-in email-link on` brings the link back.

The first time the core reads a mailbox it leaves the mail already there alone and reads only what
arrives afterwards; set `HD_IMAP_IMPORT_EXISTING=true` to turn the existing mail into tickets too.

Replies wait in an outbox in the database and are sent every few seconds; a failed attempt is
retried after 30 s, then twice as long each time (up to an hour), eight times in all; after that
the outbox gives up and the ticket shows the message as not sent. The test mail
server accepts every recipient, so replies sent locally never leave it.

## First run

```sh
cargo run -p hd-core -- migrate
cargo run -p hd-core -- customer add "Northgate Studio" --help-desk --domain northgate.test
cargo run -p hd-core -- customer add "Brightfield" --domain brightfield.test
HD_AGENT_PASSWORD=dev-password cargo run -p hd-core -- agent add marco@northgate.test --name "Marco Lenti"
cargo run -p hd-core -- serve
```

As the first agent, Marco gets the Administrator role (`hd role list` and `hd agent --help` show
the rest; passwords need at least 12 characters).

In another terminal, the UI:

```sh
cd web
npm install
npm run dev                   # http://localhost:5173, /api is proxied to the core
```

The requesters' portal is at http://localhost:5173/portal/. Its sign-in links need
`HD_PUBLIC_URL=http://localhost:5173` in `.env` besides `HD_MAIL_FROM`; ask for one with the
address of a requester, such as one who wrote a [test mail](#sending-a-test-mail), and the core
sends it to the test mail server, which keeps it in that address's mailbox (GreenMail creates
one per address, with the address as user and password). Until the outbox sends it, the e-mail
also waits in the table `portal_sign_in_mail`.

## Sending a test mail

```sh
printf 'From: Ada Ferrini <ada@brightfield.test>\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <first@brightfield.test>\r\nSubject: PC will not start\r\n\r\nIt shows a black screen.\r\n' > first.eml
curl smtp://127.0.0.1:25025 --mail-from ada@brightfield.test --mail-rcpt helpdesk@helpdesk.test -T first.eml
```

Within `HD_IMAP_POLL_SECONDS` the core reads it: a sender whose domain belongs to a customer opens a
ticket, any other sender lands in the inbox.

## The Assistant

The Assistant is an add-on (`addons/assistant`, details in its README). To try it locally:

```sh
cargo run -p hd-core -- addon add assistant --url http://127.0.0.1:8090   --event message.received --event ticket.opened   --scope directory:read --scope tickets:read --scope proposals:write
# copy the printed token and event secret into .env, and choose the model:
#   HD_ASSISTANT_CORE_URL=http://127.0.0.1:8080
#   HD_ASSISTANT_TOKEN=…
#   HD_ASSISTANT_EVENT_SECRET=…
#   HD_ASSISTANT_MODEL_PROVIDER=…  # anthropic, openai, mistral, gemini, azure-openai, ollama or openai-compatible
#   HD_ASSISTANT_MODEL=…           # a model of that provider
#   HD_ASSISTANT_API_KEY=…         # for the hosted providers: customers' mail goes to that service
cargo run -p hd-assistant
```

The registration prints the token and event secret once: store them right away, in `.env`. It stays
on the development database with its name, events and scopes, which cannot be changed: a second
`addon add assistant` there is refused (`there is already an add-on called assistant`).
`addon set-url` changes its URL and `addon new-token` issues a new token and event secret, as
[Registering](../sdk/README.md#registering) says.

There is no default provider or model; the Assistant does not start until both are set. Its
README lists what each provider needs. With a hosted provider every message costs a model call;
`HD_ASSISTANT_MODEL_PROVIDER=ollama` keeps the mail on this machine.

A self-hosted model (`ollama`, `openai-compatible`) gets one call at a time, since such servers are
often a single GPU shared with other work; a hosted provider gets four.
`HD_ASSISTANT_MODEL_CONCURRENCY` changes that. A model that thinks before answering can take tens
of seconds per message, so proposals appear accordingly later.

## The Zabbix add-on

The Zabbix add-on (`addons/zabbix`, details in its README) makes the hosts of the host groups
customers have into their assets, and the alerts its rules open into tickets. With the test
Zabbix above, make an API token for `Admin` in its frontend (*Users → API tokens*), then:

```sh
cargo run -p hd-core -- addon add zabbix --url http://127.0.0.1:8091 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write \
  --scope tickets:read --scope tickets:write --event ticket.state_changed
cp addons/zabbix/zabbix.example.toml zabbix.toml   # core.url http://127.0.0.1:8080,
                                                   # zabbix.url http://127.0.0.1:25180
# in .env: HD_ZABBIX_TOKEN=… and HD_ZABBIX_EVENT_SECRET=… (printed above) and
# HD_ZABBIX_API_TOKEN=… (Zabbix's)
cargo run -p hd-zabbix
```

The registration prints the token and event secret once: store them right away, in `.env`. It stays
on the development database with its name, event and scopes, which cannot be changed: a second
`addon add zabbix` there is refused (`there is already an add-on called zabbix`).
`addon set-url` changes its URL and `addon new-token` issues a new token and event secret, as
[Registering](../sdk/README.md#registering) says.

Its host groups then appear on a customer's page among the names to pick an external reference
in `Zabbix` from, and the assets of its hosts show their live details from Zabbix. For alerts, add
a `[webhook]` section with a secret file, listen on an address the Zabbix server's container
reaches, and import and set up the media type as the add-on's README says (*Alerts*).

## The MeshCentral add-on

The MeshCentral add-on (`addons/meshcentral`, details in its README) sends MeshCentral's device
groups to the core as the name list of its system, and makes the devices of the groups customers
have into their assets, of the kind its rules give (`[[assets.kinds]]`, by OS, OS description and
group, else `assets.default_kind`, which is required), whose live details it answers with links
into MeshCentral at `meshcentral.public_url`. With the test MeshCentral above, give it an
account, link the account to a group and make a login token as the README says (*Setting up
MeshCentral*), then:

```sh
cargo run -p hd-core -- addon add meshcentral --url http://127.0.0.1:8092 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write
cp addons/meshcentral/meshcentral.example.toml meshcentral.toml
# core.url http://127.0.0.1:8080, meshcentral.url https://127.0.0.1:25443/,
# meshcentral.public_url https://meshcentral.test:25443/ (see below),
# meshcentral.ca_file target/meshcentral-root.pem; assets.default_kind and the kinds of the
# rules are names of the help desk's list of asset kinds
# in .env: HD_MESHCENTRAL_TOKEN=… and HD_MESHCENTRAL_EVENT_SECRET=… (printed above),
# HD_MESHCENTRAL_LOGIN_TOKEN_USER=… and HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD=… (the login token's)
cargo run -p hd-meshcentral -- check
cargo run -p hd-meshcentral
```

The registration prints the token and event secret once: store them right away, in `.env`. It stays
on the development database with its name and scopes, which cannot be changed: a second `addon add
meshcentral` there is refused (`there is already an add-on called meshcentral`). `addon set-url`
changes its URL and `addon new-token` issues a new token and event secret, as
[Registering](../sdk/README.md#registering) says.

Its device groups then appear on a customer's page among the names to pick an external reference
in `MeshCentral` from, and once a customer has one, the devices of that group appear among the
customer's assets with the state and summary MeshCentral gives each, and on each one's page with
its live details and links. Link the account to *Seeded MeshAgent
devices* too to see devices with serial numbers, and with Desktop, Terminal and Files links. The
test MeshCentral's page refuses a browser that reaches it by another address than its
certificate's name, *meshcentral.test* ("Invalid origin in HTTP request"): that is why
`meshcentral.public_url` names it, and the links open once the hosts file maps it to 127.0.0.1.

## Tests

```sh
cargo test                    # needs the database: each test gets a fresh one from sqlx
cargo test -- --ignored       # tests that also need the test mail server, Keycloak, the TLS test
                              # database, the test Zabbix and the test MeshCentral
```

The Zabbix add-on's ignored tests start the core's binary, so build it first
(`cargo build -p hd-core`), and reach the test Zabbix at `HD_TEST_ZABBIX_URL` (default
`http://127.0.0.1:25180`); CI runs them in a job of their own. The tests of alerts serve the
add-on's webhook to the Zabbix server, which reaches them at `HD_TEST_ZABBIX_WEBHOOK_HOST`
(default `host.docker.internal`); with Podman on Windows or macOS give the host's address as its
virtual machine sees it (the add-on's README says how).

The MeshCentral add-on's ignored tests start the core's binary too, and reach the test
MeshCentral at `HD_TEST_MESHCENTRAL_URL` (default `https://127.0.0.1:25443`), with TLS verified
against the root certificate in the file `HD_TEST_MESHCENTRAL_CA_FILE` names (copied out as
above), signed in as `admin` with `HD_TEST_MESHCENTRAL_ADMIN_PASSWORD` (default
`meshcentral-dev-admin`). Each test makes its own account, login token, device groups and devices
there, and removes them; the tests of the domains the add-on refuses sign in as `hd-addon` on
them, and those of serial numbers and hardware UUIDs link their account to the seeded group, which
they leave as it is. CI runs them in the job `meshcentral`.

The help desk supports PostgreSQL 16 and later: CI runs the core's tests on 16 and on 18, the
version of `compose.yaml`. To run them on 16 locally, start a server of that version on a port of
its own and point `DATABASE_URL` at it:

```sh
podman run -d --name hd-pg16 -p 127.0.0.1:25416:5432 \
  -e POSTGRES_USER=hd -e POSTGRES_PASSWORD=hd -e POSTGRES_DB=hd docker.io/library/postgres:16
DATABASE_URL=postgres://hd:hd@127.0.0.1:25416/hd cargo test
podman rm -f -v hd-pg16
```

The test of verified TLS to the database (`core/tests/database_tls.rs`) connects with
`verify-full` to a PostgreSQL serving TLS with a certificate from a test authority, with and
without that authority in `HD_DATABASE_CA_FILE`. `scripts/tls-test-database.sh` makes the
authority and the certificate with openssl, into the folder it is given (never the repository),
starts the server in the container `hd-dev-db-tls` on 127.0.0.1:25455, and prints the two
variables the test reads:

```sh
bash scripts/tls-test-database.sh target/tls-test-database
# HD_TEST_TLS_DATABASE_URL=postgres://hd:hd@127.0.0.1:25455/hd
# HD_TEST_TLS_DATABASE_CA_FILE=…/target/tls-test-database/ca.crt
podman rm -f -v hd-dev-db-tls  # when done
```

Add the two lines to `.env` once: the script writes the same files each time it starts the
server again. Without them the test says it is skipped, except in CI, where it fails;
`CONTAINER_ENGINE=docker` runs the script with Docker, as CI does.

The tests that run the `hd` binary (`core/tests/`) never give it the database of `DATABASE_URL`,
which is the one the core runs on during development: each creates a database of its own on that
server and drops it afterwards, also when the test fails, so no test migrates the development
database to the migrations of the branch it runs from. The tests of the separate database
parameters (`core/tests/database_parameters.rs`) also create a PostgreSQL user of their own that
owns it. The user of `DATABASE_URL` therefore needs to be allowed to create both: `hd`, the test
server's user, is a PostgreSQL superuser.

The UI's unit tests run with Vitest, without the core or a browser:

```sh
cd web
npm test                      # once; npx vitest watches and runs them again on each change
```

They are the `*.test.ts` files beside the code they test in `web/src`, such as
`liveFormat.test.ts`, which checks how live details read in English and in Italian, and the
`*.test.mjs` files beside the build's scripts in `web/scripts`, such as `contrast-check.test.mjs`,
which checks that the contrast check fails for a pair of colours below its minimum. A test that
formats numbers or times stubs the browser's languages (`vi.stubGlobal('navigator', …)`), so that
it reads the same on any machine. CI runs them in the job `web`, before the build.

## Advisories

The workflow *Advisories* (`.github/workflows/advisories.yml`) checks the dependencies in the lock
files against the advisory databases every Monday, whenever a lock file changes and by hand
(`gh workflow run advisories.yml`). It is not part of `ci.yml`, so that an advisory published today
does not stop unrelated work. The same checks here:

```sh
cargo install cargo-audit --locked
cargo audit                   # from the repository's root, where it finds .cargo/audit.toml
cd web && npm audit --omit=dev
```

A vulnerability fails it. Crates that `cargo audit` calls unmaintained, unsound or yanked are listed
as warnings and do not. When it fails, update the dependency to a fixed version
(`cargo update -p <crate>`, `npm audit fix --omit=dev`). An advisory on a crate is excluded only when
both are true:

- no fixed version can be taken: there is none, or the crate that depends on it does not accept it;
- what the advisory describes does not reach the way the project uses the crate, checked in the
  code.

Add its identifier to `ignore` in `.cargo/audit.toml`, with a comment that says why both hold and
when the exclusion goes. It goes as soon as one of the two stops being true: when a fixed version
can be taken, together with the update, or before a change that uses the crate in the way the
advisory describes. `cargo audit` does not say that an exclusion is no longer needed: whoever
updates a crate that an exclusion names, or the one that depends on it, looks. `npm audit` has no
such list; a vulnerability there is fixed by an update, or by an `overrides` entry in
`web/package.json` that takes the fixed version of an indirect dependency.

## The time-zone database

The calculator of working time (`core/src/working_time.rs`) counts the hours of an SLA's coverage
in the installation's time zone, and needs the rules of the time zones for it: when the clocks
change, and by how much. They come from the IANA time-zone database as the crate `jiff-tzdb`
carries it, built into the core. The core reads no time-zone data from the machine it runs on, so
that it counts the same hours on every platform and in every container image, and a host that
updates its own data changes nothing.

`core/Cargo.toml` pins `jiff-tzdb` to one version (`=`), and says beside it which release of the
IANA database that version carries, so that `cargo update` never changes the rules by itself. The
rules of a time zone change when its country changes them, a few times a year somewhere in the
world; a new release of the database then comes out, and a new version of the crate after it. To
take it:

```sh
# in core/Cargo.toml: the new version of jiff-tzdb, and the release it carries in the comment
cargo test -p hd-core working_time    # moves Cargo.lock to it, as any cargo command without --locked
```

If the new version needs a newer `jiff`, the crate that reads the data, `cargo update -p jiff@1`
takes it (`Cargo.lock` holds an older `jiff` too, for a crate that nothing here builds, so the
name alone does not say which). The release notes say which release of the database the product
carries from then on: an installation gets the new rules by upgrading. A deadline already worked
out is not worked out again. The licence of the new version is read by hand before it is taken,
as no check of the repository reads the licences of crates.

National holidays are not part of that database: the calculator works them out
(`core/src/working_time/holidays.rs`), from the list in `docs/domain-rules.md` (SLAs), which names
the law each one comes from. A law that adds, moves or removes a holiday is a change to that list
and to that page, with the year it counts from and a test for the year before.

## API specification

`cargo run -p hd-core -- openapi` prints the OpenAPI specification without touching the database; the running
core also serves it at `/api/openapi.json`.

Every route an agent calls takes the header `hd-refresh` (any value), which its description states
once: the request is one the UI makes on its own, on a timer, and needs a live session without
counting as the agent's activity (ADR 0013). In the UI, `usePoll` (`web/src/usePoll.ts`) sends it
for every poll; a request the agent causes goes without it. A request a poll's answer sets off, as
the live details a refreshed asset list then asks for, is the UI's own too and sends it: the screen
keeps whether its latest read was its own in a ref, `ownLatest` (`web/src/AssetPage.tsx`,
`web/src/AssetList.tsx`), and passes that on.

`npm run api` (in `web/`) regenerates `web/openapi.json` and the TypeScript types in
`web/src/api/schema.d.ts` from the core; run it after changing the API. It runs openapi-typescript
through `npx` with its own TypeScript 5, because it does not support the TypeScript 7 the UI is
built with.

## The documentation site

`site/` makes a site of the repository's Markdown files with
[Starlight](https://starlight.astro.build/). The files stay where they are, readable on GitHub and
named by the chart, the code and the scripts; `npm run pages` writes the copies Starlight reads, with
the title it wants and with their links turned into those of the site or, for files it does not have,
into links to GitHub. `site/settings.mjs` says which files are pages, in which order, and where the
site is: add a new page there.

```sh
cd site
npm ci
npm run dev      # http://localhost:4321/appticket/; after changing a page, npm run pages
npm test
npm run build    # fails on a link to a page or a heading that is not there
```

CI builds it on every pull request. Each final release publishes it on GitHub Pages
(`.github/workflows/docs-site.yml`), with the version it describes beside its name. To publish it by
hand, `gh workflow run docs-site.yml -f version=1.2.3`, or without a version for `main`, which the site
then says; the versions before `site/` cannot be published. In another repository, choose "GitHub Actions" first as the source under Settings, Pages.

The site's address is `HD_DOCS_URL`, which the UI is built with too, for its links to the guide. The
release and publishing workflows take it from the repository's variable of that name
(`gh variable set HD_DOCS_URL --body https://docs.example.com/`) or, without it, from the repository
itself: `https://<owner>.github.io/<repository>/`. So a repository moved to another organization needs
no change, unless its site has a domain of its own. The UI has the address of its own build: installs
get a new one with the next version.

`npm audit` lists vulnerabilities of packages that only build the site, from files of this
repository: none of them is in what is published.
