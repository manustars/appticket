# Installing with Compose

The help desk installs on a single host with Docker Compose, or with Podman (`podman compose`),
from the archive attached to each GitHub release, `hd-compose-<version>.tar.gz`
([ADR 0009](adr/0009-two-ways-to-install-three-ways-to-get-the-database.md)).
[Deploying the help desk](deploy.md) describes the images and the archive, and what to do once
the help desk runs: the first agent, roles, signing in through an identity provider,
[importing customers](importing.md), the Assistant. What is the same for every install, a
PostgreSQL database of your own, TLS to it and secrets read from files, is in
[Running on a PostgreSQL database of your own](external-database.md). On Kubernetes, the help
desk installs with its Helm chart instead ([Installing on Kubernetes](kubernetes.md)).

Install the [latest release](https://github.com/manustars/appticket/releases/latest), for a
trial too, and follow this guide as its tag has it,
`https://github.com/manustars/appticket/blob/v1.2.3/docs/compose.md` for 1.2.3: the guide on
`main` may describe what no release has yet.

The commands on this page are Docker's, run in the install's directory; with Podman, `podman
compose` takes the place of `docker compose` ([Podman](#podman)).

The install's files are those of the archive, `deploy/compose` in the repository. The
`compose.yaml` at the root of the repository is not an install: it is the development stack, the
Compose project `hd-dev`, with PostgreSQL, a test mail server and a test identity provider, and
its profiles `zabbix` and `meshcentral` start a test Zabbix and a test MeshCentral, not the
add-ons.

## Quick start

A production install, in this order; each step's section has its commands:

1. Check the [prerequisites](#prerequisites): Compose 2.20.2 or later, the ports, and for
   production a host name, HTTPS and the mail servers.
2. To try the help desk first, follow [Trying it on one machine](#trying-it-on-one-machine), and
   remove the trial before the production install.
3. Download, check and unpack the release's archive, and copy `.env.example` to `.env`
   ([Install](#install)).
4. Set the install's [settings](#the-settings) in `.env`, and the mail servers' URLs in files of
   `secrets/`.
5. Start it, [with its own PostgreSQL](#with-the-installs-own-postgresql) or
   [on an existing database](#with-an-existing-database).
6. Put [HTTPS](#https) in front of the core: the proxy the host has, or the install's Caddy.
7. Add the help desk's own organization and the first agent, and go on with
   [First steps](#first-steps).
8. [Import](importing.md) the customers, their sites, requesters and assets, if they are in CSV
   files.
9. Add [the add-ons](#the-add-ons) the help desk uses, each once the help desk runs.
10. Check the [backups](#backups): the database dumps run every day with the install's own
    PostgreSQL (the profile `db`), and beside an existing database with the profile `dumps`;
    copy them off the host.

Later: [Upgrades](#upgrades), [Restore](#restore) and [Moving to Kubernetes](#moving-to-kubernetes).

## Prerequisites

What every install needs, a trial ([Trying it on one machine](#trying-it-on-one-machine))
included:

- Docker Engine with Compose 2.20.2 or later (`docker compose version`), or Podman with Docker
  Compose as its compose provider ([Podman](#podman)). `compose.yaml` makes the core wait for
  the install's own PostgreSQL only when its profile `db` is on (`depends_on` with
  `required: false`). Compose 2.19 refuses the file; 2.20.0 takes it, but refuses to start the
  core without the profile `db` (`no such service: db`); 2.20.2 starts it (2.20.1 has not been
  tried).
- A POSIX shell for the commands, such as bash: the system's on Linux and macOS; on Windows, WSL,
  or Git Bash after `export MSYS_NO_PATHCONV=1`, without which Git Bash turns a path inside a
  container, such as `/dumps/…`, into one of its own installation
  (`C:/Program Files/Git/dumps/…`) and a dump copied off the host comes out empty. PowerShell
  and `cmd` do not run them: `<` and the heredocs are a POSIX shell's.
- A host that is amd64 (x86-64) or arm64 (64-bit ARM): the images are published for both
  (those of 0.6.0 and earlier for amd64 only).
- `curl`, `sha256sum` and `tar`, to download and unpack the archive (on macOS, `shasum -a 256`
  in place of `sha256sum`).
- The ports the install publishes on the host, free there; each has a setting of `.env` that
  moves it, and only the first is always used:

  | Port | Address | What | With | Moved by |
  |---|---|---|---|---|
  | 8080 | `127.0.0.1` | The core, for the proxy in front of it (or the browser, in a trial) | always | `HD_HTTP_PORT`, `HD_HTTP_ADDRESS` |
  | 80, 443 | every address of the host | Caddy, for HTTPS | the profile `https` | `HD_CADDY_HTTP_PORT`, `HD_CADDY_HTTPS_PORT` |
  | 8091 | `127.0.0.1` | The Zabbix add-on's webhook, for the proxy | the profile `zabbix` | `HD_ZABBIX_PORT`, `HD_ZABBIX_ADDRESS` |
  | 3025, 3143 | `127.0.0.1` | The test mail server's SMTP and IMAP | the profile `greenmail` | `HD_GREENMAIL_SMTP_PORT`, `HD_GREENMAIL_IMAP_PORT` |

- The network of the install's containers, `172.16.0.0/24`, unless it overlaps one that the host
  reaches: then another in `HD_SUBNET` ([The settings](#the-settings)).

For production, besides:

- A host name that resolves to the host, for the address agents open (`HD_PUBLIC_URL`). For the
  certificate `acme` of Caddy, from Let's Encrypt, the name resolves from the Internet and the
  ports 80 and 443 are open to it
  ([reverse-proxy.md](../deploy/compose/reverse-proxy.md#caddy-the-profile-https)).
- HTTPS, which the agents' UI needs on any address but `http://localhost` (the sign-in cookie is
  marked `Secure`): a reverse proxy on the host, or the ports 80 and 443 for the Caddy that the
  install can start ([HTTPS](#https)).
- For real mail: an IMAP mailbox and an SMTP server reachable over TLS (`imaps://`, `smtps://` or
  `smtp://…?tls=required`). Without them the core reads and sends no mail.

And, each only for what uses it:

- For your own PostgreSQL, a database prepared as
  [What the DBA creates](external-database.md#what-the-dba-creates) says: PostgreSQL 16 or later,
  dedicated to the help desk and owned by the core's user. Without one, the install runs
  PostgreSQL itself.
- For the Assistant, a model service: an endpoint that the Assistant's container reaches, such as
  Ollama ([A model on the host](#a-model-on-the-host)), or a hosted provider and its API key
  ([Providers](../addons/assistant/README.md#providers)).
- For the Zabbix add-on, Zabbix 7.0 or later and an API token of the add-on's own Zabbix user
  ([its README](../addons/zabbix/README.md)), and `openssl`, which writes the webhook's secret
  ([secrets/README.md](../deploy/compose/secrets/README.md#the-zabbix-add-ons-secrets-and-configuration)).
- For the MeshCentral add-on, MeshCentral 1.1.57 or later and a login token of the add-on's own
  MeshCentral account ([its README](../addons/meshcentral/README.md)).

## Trying it on one machine

To try the help desk before choosing its address, its certificate and its mail servers: the
install's own PostgreSQL and the test mail server (the profiles `db` and `greenmail`), with the
core at `http://localhost:8080`, on the machine that runs it, and no proxy. It needs only what
every install needs, above.

1. Download and unpack the archive with the commands of [Install](#install), which end in its
   directory with `.env` copied from `.env.example`.

2. In `.env`, set these lines, in place of those of the same name or of their commented-out
   lines, and add the last, which `.env.example` does not have:

   ```sh
   COMPOSE_PROFILES=db,greenmail
   HD_PUBLIC_URL=http://localhost:8080
   HD_SECRET_IMAP_URL=./secrets/imap_url
   HD_SECRET_SMTP_URL=./secrets/smtp_url
   HD_MAIL_FROM=helpdesk@helpdesk.test
   HD_IMAP_IMPORT_EXISTING=true
   ```

   The core then reads the test mail server's mailbox and sends through it, at the URLs that
   `.env.example` gives and the commands below write to `secrets/`, readable by every user as
   [Permissions](../deploy/compose/secrets/README.md#permissions) says, whatever the `umask`; with
   `HD_IMAP_IMPORT_EXISTING`, it takes the messages already in that mailbox at its first read,
   which it leaves alone in a real one.

3. Write the mail servers' URLs and the database's password, start, and add the help desk's own
   organization and the first agent, whose password is printed once:

   ```sh
   chmod 700 secrets
   printf '%s\n' 'imap://helpdesk:helpdesk@127.0.0.1:3143/INBOX' > secrets/imap_url
   printf '%s\n' 'smtp://127.0.0.1:3025' > secrets/smtp_url
   chmod 644 secrets/imap_url secrets/smtp_url
   docker compose run --rm db-password
   docker compose up -d
   docker compose exec core hd customer add "Northgate Studio" --help-desk --domain example.com
   docker compose exec core hd agent add agent@example.com --name "Ada Agent"
   ```

4. Open <http://localhost:8080> in Chrome or Firefox on the same machine (see below), and sign
   in with that address and password. A requester's message, sent to the test mail server's port
   on the host, is in the inbox within half a minute, the core reading the mailbox every 30
   seconds:

   ```sh
   cat > message.eml <<'EOF'
   From: Bo Lindqvist <bo@brightfield.test>
   To: helpdesk@helpdesk.test
   Subject: The printer on the second floor jams

   It has jammed since this morning.
   EOF
   curl -sS smtp://localhost:3025 --mail-from bo@brightfield.test \
     --mail-rcpt helpdesk@helpdesk.test -T message.eml
   ```

The replies the agents write go to the test mail server, which keeps them and sends nothing on.
[Deploying the help desk](deploy.md#first-steps) goes on from there, as
[First steps](#first-steps) says for Compose.

The trial works at `http://localhost` only: the core publishes its port on the host's loopback
address, and the sign-in cookie is marked `Secure`, which browsers keep only over HTTPS, and
Chrome and Firefox also for `http://localhost`: from another machine, or at the host's name or
address over plain HTTP, no agent stays signed in. Safari may not keep it at `http://localhost`
either: try the help desk with Chrome or Firefox. For production, what changes is:

- `HD_PUBLIC_URL`: the `https://` address agents open, with a host name that resolves to the host.
- HTTPS in front of the core: the proxy the host has, or Caddy with the profile `https`
  ([HTTPS](#https)).
- Real mail in place of the test mail server: `greenmail` out of `COMPOSE_PROFILES`, the
  mailbox's and the SMTP server's URLs over TLS in `secrets/imap_url` and `secrets/smtp_url`,
  their address in `HD_MAIL_FROM`, and the line `HD_IMAP_IMPORT_EXISTING` removed, unless the
  mail already in that mailbox is to become messages of the help desk.

A production install starts afresh rather than from the trial, whose database holds what was
tried. Remove the trial, its containers and its volumes, the database and its dumps, in its
directory:

```sh
docker compose down -v
```

then remove the directory, and install as below. The trial's Compose project is `hd`, the same
as a production install's, which would otherwise find the trial's database.

## Install

Download the archive of the [latest release](https://github.com/manustars/appticket/releases/latest)
and its checksum, check it, and unpack it, `1.2.3` standing for the version, without the `v` of
its tag:

```sh
version=1.2.3
base=https://github.com/manustars/appticket/releases/download/v$version
curl -fLO "$base/hd-compose-$version.tar.gz"
curl -fLO "$base/hd-compose-$version.tar.gz.sha256"
sha256sum -c "hd-compose-$version.tar.gz.sha256"
tar -xzf "hd-compose-$version.tar.gz"
cd "hd-compose-$version"
cp .env.example .env
```

The archive unpacks into `hd-compose-<version>/`, whose `compose.yaml` runs the images of that
version. Keep the directory where it is: the next version unpacks beside it
([Upgrades](#upgrades)).

### The settings

`.env` holds the install's settings, and `.env.example`, which it was copied from, describes each
of them. Set at least:

- `COMPOSE_PROFILES`: what runs beside the core. `db`, as it ships, is the install's own
  PostgreSQL; leave it out for [an existing database](#with-an-existing-database). Add
  `https` for [Caddy](#https), and `greenmail` for a test mail server, not for production. The
  add-ons' profiles, `assistant`, `zabbix` and `meshcentral`, come after the first start
  ([The add-ons](#the-add-ons)).
- `HD_PUBLIC_URL`: the `https://` address agents open the help desk at, with no path
  (`http://localhost:8080` for [a trial](#trying-it-on-one-machine)); requesters' sign-in links
  lead to the [portal](deploy.md#the-requesters-portal) under it.
- `HD_HTTP_PORT` (and `HD_HTTP_ADDRESS`): where the core is published on the host for the proxy
  in front of it, `127.0.0.1:8080` unless set.
- The mail servers: `HD_SECRET_IMAP_URL`, `HD_SECRET_SMTP_URL` and `HD_MAIL_FROM`, with the URLs
  in files of `secrets/` ([Secrets of the Compose install](../deploy/compose/secrets/README.md)).
  Without them the core reads and sends no mail. Servers whose certificates come from an
  authority of your own need that authority's certificate too, in `secrets/mail_ca`, which
  `HD_MAIL_CA` names.

Nothing secret goes in `.env`: the passwords, the mail servers' URLs and the tokens are files in
`secrets/`, which [its README](../deploy/compose/secrets/README.md) lists with the permissions
they need. A setting changed later takes effect with `docker compose up -d`, which recreates the
services whose settings changed; a secret changed later, as the README says.

`compose.yaml` names the Compose project `hd`, whatever the directory: the containers, the
network `hd_default` and the volumes `hd_db-data` and `hd_dumps` are named after it, so that the
directory of the next version finds them. A second install on the same host needs another name,
`COMPOSE_PROJECT_NAME` in its `.env`, besides a port (`HD_HTTP_PORT`) and a subnet (`HD_SUBNET`,
[reverse-proxy.md](../deploy/compose/reverse-proxy.md#the-proxys-address-and-hd_subnet)) of its
own; its network and volumes are then named after that name where these pages say `hd_`.

### With the install's own PostgreSQL

With the profile `db`, keep the database's settings of `.env.example` as they are. Close
`secrets/` to the other users of the host, write the database's password once, and start:

```sh
chmod 700 secrets
docker compose run --rm db-password
docker compose up -d
docker compose ps
curl -sS "http://$(docker compose port core 8080)/api/health"
```

The second command writes a random password to `secrets/db_password`, which the database is
created with on its first start
([The database's password](../deploy/compose/secrets/README.md#the-databases-password)). The
core waits for the database, applies its migrations and serves: `/api/health`, at the address
where the core is published on the host, which `docker compose port core 8080` prints
(`127.0.0.1:8080`, or the `HD_HTTP_ADDRESS` and `HD_HTTP_PORT` of `.env`), answers
`{"status":"ok"}` once it reaches the database (and 503 while it does not); run `curl` again if
the core has not started yet. The database's dumps run every day at 02:30 UTC
([Backups](#backups)).

The core's log warns at every start that `the database is not on this machine and is reached
with sslmode disable`: the install's own PostgreSQL serves no TLS and only the containers of the
install reach it, by the name `db`, and `.env.example` sets `HD_DATABASE_SSLMODE=disable` so
that the log names that choice ([TLS](external-database.md#tls)).

### With an existing database

Without the profile `db`, the core uses the database that `.env` names. In this order:

1. In `.env`, set `HD_DATABASE_HOST`, `HD_DATABASE_PORT`, `HD_DATABASE_NAME` and
   `HD_DATABASE_USER`, as [Connecting](external-database.md#connecting) describes them. Remove
   the line `HD_DATABASE_SSLMODE=disable`, so that the core verifies the database's certificate
   (`verify-full`, [TLS](external-database.md#tls)), and add the profile `dumps` to
   `COMPOSE_PROFILES` for the dumps of [Backups](#backups), unless the database is backed up
   otherwise.

2. For a database whose certificate comes from an authority of your own, put that authority's
   certificate, in PEM, in `secrets/database_ca` and name it in `.env`:

   ```sh
   HD_DATABASE_CA=./secrets/database_ca
   ```

   The core trusts it besides the public authorities
   ([A private authority](external-database.md#a-private-authority)), and the dumps verify the
   database's certificate against it
   ([How the dumps reach the database](../deploy/compose/dumps.md#how-the-dumps-reach-the-database)).
   Without it, the certificate must come from a public authority, which the core verifies it
   against while the dumps require TLS without verifying it, unless `HD_DATABASE_SSLMODE` sets a
   weaker mode, which the core logs at every start.

3. Write the password of the database's user, the file `secrets/db_password`, and start:

   ```sh
   chmod 700 secrets
   printf '%s\n' 'Lantern@river/72:quiet' > secrets/db_password
   docker compose up -d
   ```

## HTTPS

The core serves plain HTTP; HTTPS is the job of a reverse proxy in front of it. What any proxy
must do (serve `HD_PUBLIC_URL`, add `X-Forwarded-For`, accept requests of 10 MiB) is in
[Behind a reverse proxy](deploy.md#behind-a-reverse-proxy). With Compose, it is one of:

- **The proxy the host already has**, such as nginx, Traefik or Caddy, passing requests on to
  `http://127.0.0.1:8080` (`HD_HTTP_PORT`).
  [deploy/compose/reverse-proxy.md](../deploy/compose/reverse-proxy.md) says which address the
  core sees it connect from, the gateway of the install's network `HD_SUBNET`, which the core
  trusts as its proxy unless `HD_TRUSTED_PROXIES` says otherwise, and has an example for each:
  [nginx](../deploy/compose/examples/nginx.conf), the one the install's test runs,
  [Traefik](../deploy/compose/examples/traefik.yaml), not tested, and
  [Caddy](../deploy/compose/examples/Caddyfile).
- **Caddy, started by the install**, for a host with no proxy of its own: add `https` to
  `COMPOSE_PROFILES`, and choose its certificate with `HD_HTTPS_CERTIFICATE`: `acme` (Let's
  Encrypt, the default, for a host name that leads to this host from the Internet), `files` (your
  own, in `secrets/tls_certificate` and `secrets/tls_key`) or `internal` (Caddy's own authority,
  for a LAN or a trial).
  [The profile `https`](../deploy/compose/reverse-proxy.md#caddy-the-profile-https) says what
  each needs.

The core sends the headers that tell a browser what a page may do: the type of a file is not
guessed, other sites are not told the help desk's addresses, pages load from the installation
alone, nothing runs in the API's answers, and no other site shows the help desk in a frame unless
`HD_FRAME_ANCESTORS` in `.env` names it
([Headers for the browser](deploy.md#headers-for-the-browser)). It does not send
`Strict-Transport-Security`, which belongs to the proxy, since that is what ends TLS: the
[examples](../deploy/compose/reverse-proxy.md#strict-transport-security) say how to add it, and
neither they nor Caddy of the profile `https` send it by themselves.

## First steps

The `hd` command runs inside the core's container, with the core's database settings. The help
desk's own organization and the first agent, whose password is generated and printed once:

```sh
docker compose exec core hd customer add "Northgate Studio" --help-desk --domain example.com
docker compose exec core hd agent add agent@example.com --name "Ada Agent"
```

The agent then signs in at `HD_PUBLIC_URL`. [Deploying the help desk](deploy.md#first-steps)
goes on from there, the same for every install, with the commands shown for Kubernetes, and so
does [importing customers](importing.md): where they have
`kubectl -n helpdesk exec deploy/hd-core -- hd …`, run `docker compose exec core hd …`, and
`docker compose exec -T core hd …` where they have `exec -i` to give a file on standard input. Where
it sets values of the chart, set the environment variables it names in `.env`; `.env.example`
lists those the install passes on. The identity provider's client secret is the file
`secrets/oidc_client_secret`, and that of the identity provider for requesters
`secrets/portal_oidc_client_secret`. Its sections on the add-ons are not to be translated so: this
install reaches the add-ons at other URLs, and [The add-ons](#the-add-ons) gives their commands in
full.

### The add-ons

Each add-on is added to the running install on its own, in this order:

1. Register it on the core with its commands below, which write the token and event secret that
   the core prints once to their files of `secrets/`, then write the add-on's other secrets and
   settings, as [secrets/README.md](../deploy/compose/secrets/README.md) says for each.
2. Add its profile to `COMPOSE_PROFILES` in `.env`, after those already there, such as
   `COMPOSE_PROFILES=db,https,assistant`.
3. Start it, and read its log:

   ```sh
   docker compose up -d
   docker compose logs assistant     # or zabbix, or meshcentral
   ```

   `up -d` creates the add-on's container and leaves the services already running as they are.

Not before: with the profile set and a file still missing, such as `secrets/assistant_token` or
`zabbix.toml`, Compose does not create the add-on's container, and `up` fails on that file. Write
it and run `docker compose up -d` again.

The core reaches each add-on at its service's name in `compose.yaml`, the URL each command below
gives, not at the chart's Service that [Deploying the help desk](deploy.md#the-assistant) names.
Each command after the registration runs only if the one before it succeeded, so that a
registration run again, which the core refuses, leaves the files as they were; being in
`secrets/`, they go with the install's other secrets into each upgrade.
[Registering](../sdk/README.md#registering) says how a mistake is put right: `hd addon new-token`
prints a new token and event secret in the lines `hd addon add` prints, so that the same `sed`
commands write them to the add-on's files.

#### The Assistant

The profile `assistant`. Registered, with the files of its token and event secret written:

```sh
docker compose exec -T core hd addon add assistant --url http://assistant:8090 \
  --event message.received --event ticket.opened \
  --scope directory:read --scope tickets:read --scope proposals:write > secrets/addon.txt &&
  sed -n 's/^token: //p' secrets/addon.txt > secrets/assistant_token &&
  sed -n 's/^event secret: //p' secrets/addon.txt > secrets/assistant_event_secret
rm secrets/addon.txt
```

The core prints the token and event secret once, and no command shows them again: the commands
store them right away in their files, then their only copy. The name, the events and the scopes
cannot be changed, and a second registration is refused (`there is already an add-on called
assistant`); `hd addon set-url` changes the URL and `hd addon new-token` issues a new token and
event secret. Its model service is set in `.env` as
[The Assistant's token and event secret](../deploy/compose/secrets/README.md#the-assistants-token-and-event-secret)
says, and for a model on the host as [A model on the host](#a-model-on-the-host) says. Its log
says `connected to the core` once the core took its token.

#### The Zabbix add-on

The profile `zabbix`. Registered, with the files of its token and event secret written:

```sh
docker compose exec -T core hd addon add zabbix --url http://zabbix:8091 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write \
  --scope tickets:read --scope tickets:write --event ticket.state_changed > secrets/addon.txt &&
  sed -n 's/^token: //p' secrets/addon.txt > secrets/zabbix_token &&
  sed -n 's/^event secret: //p' secrets/addon.txt > secrets/zabbix_event_secret
rm secrets/addon.txt
```

The core prints the token and event secret once, and no command shows them again: the commands
store them right away in their files, then their only copy. The name, the event and the scopes
cannot be changed, and a second registration is refused (`there is already an add-on called
zabbix`); `hd addon set-url` changes the URL and `hd addon new-token` issues a new token and
event secret. Its other secrets and its settings, in `zabbix.toml` beside `compose.yaml`, are
written as
[The Zabbix add-on's secrets and configuration](../deploy/compose/secrets/README.md#the-zabbix-add-ons-secrets-and-configuration)
says. The reverse proxy passes `/webhook` on to it, where Zabbix's media type sends its alerts
([reverse-proxy.md](../deploy/compose/reverse-proxy.md#the-zabbix-add-ons-webhook)). Its log
says `receiving Zabbix's alerts through its webhook` once it runs; it starts without a Zabbix
that answers, and tries again at each round.
[Checking an alert against the rules](../addons/zabbix/README.md#checking-an-alert-against-the-rules)
gives its `check` command for this install.

#### The MeshCentral add-on

The profile `meshcentral`. Registered, with the files of its token and event secret written:

```sh
docker compose exec -T core hd addon add meshcentral --url http://meshcentral:8092 \
  --scope directory:read --scope catalog:write --scope names:write \
  --scope conflicts:write > secrets/addon.txt &&
  sed -n 's/^token: //p' secrets/addon.txt > secrets/meshcentral_token &&
  sed -n 's/^event secret: //p' secrets/addon.txt > secrets/meshcentral_event_secret
rm secrets/addon.txt
```

The core prints the token and event secret once, and no command shows them again: the commands
store them right away in their files, then their only copy. The name and the scopes cannot be
changed, and a second registration is refused (`there is already an add-on called meshcentral`);
`hd addon set-url` changes the URL and `hd addon new-token` issues a new token and event secret.
Its other secrets and its settings, in `meshcentral.toml` beside `compose.yaml`,
are written as
[The MeshCentral add-on's secrets and configuration](../deploy/compose/secrets/README.md#the-meshcentral-add-ons-secrets-and-configuration)
says, with, for a MeshCentral whose certificate is its own, MeshCentral's root certificate in the
file `HD_MESHCENTRAL_CA` names, which the add-on is given in `HD_MESHCENTRAL_CA_FILE`. Only the
core reaches it, inside the install, and the reverse proxy has nothing to pass on to it. Its log
says `answering the core's reads of their live details` once it runs; it starts without a
MeshCentral that answers, and tries again.
[Checking the connection](../addons/meshcentral/README.md#checking-the-connection) gives its
`check` command for this install.

### A model on the host

The Assistant runs in a container, whose loopback address is its own: Ollama's default address
([Providers](../addons/assistant/README.md#providers)), `http://127.0.0.1:11434`, would be the
Assistant's container, not the host. For Ollama, or another model service, on the host that runs
the install:

- It must listen on more than the host's loopback address, which Ollama listens on alone unless
  its setting `OLLAMA_HOST` says otherwise, such as `0.0.0.0:11434`
  ([Ollama's FAQ](https://docs.ollama.com/faq) says where to set it). Ollama asks for no
  credentials: whatever reaches that port can run its models, and pull or delete them. Close the
  port to other machines with a firewall on the host that lets only the install's network,
  `HD_SUBNET`, reach it.
- The Assistant reaches the host by the name `host.docker.internal`, which a
  `compose.override.yaml` beside `compose.yaml` gives it; Compose reads that file with
  `compose.yaml`, and [Upgrades](#upgrades) says to copy it into the next version's directory:

```yaml
services:
  assistant:
    extra_hosts:
      - host.docker.internal:host-gateway
```

In `.env`, with a model pulled into Ollama, the model's address is then the host's name:

```sh
HD_ASSISTANT_MODEL_PROVIDER=ollama
HD_ASSISTANT_MODEL=llama3.2
HD_ASSISTANT_MODEL_URL=http://host.docker.internal:11434
```

`docker compose up -d` recreates the Assistant with them. Its log warns at startup that
customers' mail may leave this machine, since the model's address is not a loopback one; with the
model on the host, the mail stays on the host all the same.

With Podman, which gives the containers the name `host.docker.internal` itself, the override does
no harm. On Windows and macOS, though, Podman runs the containers in its machine, a virtual
machine: the host they reach is that machine, not the desktop, where Ollama usually runs.

## Backups

With the profile `db`, and with `dumps` beside an existing database, the service `dumps-schedule`
dumps the database every day at `HD_DUMPS_TIME` (02:30 UTC) to the volume `dumps`, which keeps
the latest `HD_DUMPS_KEEP` (7). `docker compose run --rm dumps` takes one now.
[Dumps of the Compose install](../deploy/compose/dumps.md) says how they reach the database, how
to list them and how to copy them off the host, which they share a disk with.

## Upgrades

Each version is a directory of its own: the new one is unpacked beside the old, takes its `.env`,
its secrets and the add-ons' configurations, and finds the same volumes, named after the project.
The new version, `1.2.4` here, is usually the
[latest release](https://github.com/manustars/appticket/releases/latest): read its notes, what
changes with it in [Upgrading](upgrading.md), and this guide as its tag has it (`https://github.com/manustars/appticket/blob/v1.2.4/docs/compose.md`),
first. From the directory that holds the old version, `1.2.3` here:

1. Download and check the new version's archive, copy the old version's `.env`, `secrets/` and
   add-ons' configurations into its directory, and unpack the archive over them:

   ```sh
   old=1.2.3
   version=1.2.4
   base=https://github.com/manustars/appticket/releases/download/v$version
   curl -fLO "$base/hd-compose-$version.tar.gz"
   curl -fLO "$base/hd-compose-$version.tar.gz.sha256"
   sha256sum -c "hd-compose-$version.tar.gz.sha256"
   mkdir "hd-compose-$version"
   cp -pR "hd-compose-$old/.env" "hd-compose-$old/secrets" "hd-compose-$version/"
   for config in zabbix.toml meshcentral.toml compose.override.yaml; do
     if [ -f "hd-compose-$old/$config" ]; then
       cp -p "hd-compose-$old/$config" "hd-compose-$version/"
     fi
   done
   tar -xzf "hd-compose-$version.tar.gz"
   diff "hd-compose-$old/.env.example" "hd-compose-$version/.env.example"
   ```

   The archive holds no `.env`, no secret and no add-on's configuration, so it replaces only the
   files it ships. The add-ons' configurations are `zabbix.toml` and `meshcentral.toml` beside
   `compose.yaml`, copied when the old version has them: without its file, an add-on whose
   profile `.env` names makes `up` fail at step 4. So is a `compose.override.yaml`, which
   Compose reads beside `compose.yaml`, such as that of
   [A model on the host](#a-model-on-the-host). `secrets/` holds the certificate and key of
   `files` and the authorities' certificates as well; a file that `.env` names elsewhere in the
   old directory is to be copied too. A file of the archive changed in the old directory, such
   as the `Caddyfile`, is replaced by the new version's: once the archive is unpacked, `diff` the
   two and make the change again in the new one. The `diff` of `.env.example` above shows the
   settings that came or changed, to set in `.env` if need be, beside the addresses of the
   repository's pages, which name the version.

2. Download the new version's images, while the old version still runs:

   ```sh
   cd "hd-compose-$version"
   docker compose pull
   ```

3. Stop the old version's core, take a dump, which is the one to go back to, copy it into the
   old directory, with the name the dump says it took in place of `hd-20261125T023000Z.dump`,
   and stop the old version:

   ```sh
   cd "../hd-compose-$old"
   docker compose stop core
   docker compose run --rm dumps
   docker compose run --rm -T dumps cat /dumps/hd-20261125T023000Z.dump > hd-20261125T023000Z.dump &&
     docker compose down
   ```

   `down` runs only once the copy has succeeded, and keeps the volumes: the database and the
   dumps. The copy outlives the dumps' volume,
   which keeps only the latest `HD_DUMPS_KEEP`.

4. Start the new version:

   ```sh
   cd "../hd-compose-$version"
   docker compose up -d
   docker compose ps
   ```

   The core applies the new version's migrations before it serves. Mail waits in the mailbox
   meanwhile, and is read when the core starts.

Keep the old directory, and the dump copied into it, until the new version has proved good. To
go back to the old version, restore that dump in the old directory rather than start the old
version on the database as the new one left it, with the new version's migrations applied:
whatever the help desk did after step 3 is lost. Stop the new version, remove the database's
volume, `hd_db-data` (named after the project, the `COMPOSE_PROJECT_NAME` of `.env` when it sets
one), restore and start, from the directory that holds both versions:

```sh
cd "hd-compose-$version"
docker compose down
cd "../hd-compose-$old"
docker volume rm hd_db-data &&
  docker compose run --rm -T dumps restore < hd-20261125T023000Z.dump &&
  docker compose up -d
```

The restore runs only once the volume is removed, never into the database as the new version
left it. It starts the database alone, which creates it anew with the password of
`secrets/db_password`, and ends with `restored`
([Restoring into a fresh install](../deploy/compose/dumps.md#restoring-into-a-fresh-install)).

With [an existing database](#with-an-existing-database) there is no volume to remove, and the
restore goes into the database that `.env` names, which is to be emptied first: restored into
the database as the new version left it, the dump would replace its own tables and leave those
the new version's migrations added. Stop the new version with `docker compose down` in its
directory, have the DBA drop the database and create it again, then restore and start in the old
directory, as
[Restoring into an existing database](../deploy/compose/dumps.md#restoring-into-an-existing-database)
says.

A version that moves the install's PostgreSQL to a new major version says so in its notes, with
the dump and the restore it takes.

### Upgrading from 0.9: sessions end with the browser

Sessions now end when the browser closes, after an hour without the agent's activity and ten
hours after the sign-in, however the agent signed in
([Sessions](deploy.md#sessions)); `HD_SESSION_IDLE_MINUTES` and `HD_SESSION_MAX_HOURS` in `.env`
change the hour and the ten hours. The upgrade ends every session open before it: every agent
signs in again.

`HD_OIDC_SESSION_HOURS` is gone. A `.env` that still sets it keeps the core from starting, with a
message naming the settings that replace it: remove it from `.env`, and set
`HD_SESSION_MAX_HOURS` if its value is to stay the most a session lasts.

With an identity provider, signing out now also ends the provider's session, and the provider
sends the agent back to the help desk's sign-in page: register `HD_PUBLIC_URL` followed by `/`,
such as `https://helpdesk.example.com/`, as a post-logout redirect URI of the client at the
provider (Keycloak: Valid post logout redirect URIs), or the provider shows an error in place of
the sign-in page.

Requesters get a portal at `HD_PUBLIC_URL` followed by `/portal/`, where they sign in with a link
sent by e-mail ([The requesters' portal](deploy.md#the-requesters-portal)). Nothing in `.env`
changes: the links use `HD_PUBLIC_URL` and the mail settings already there. The upgrade adds the
portal's tables and keeps everything else as it was.

## Restore

A dump restores into a database before the core first starts on it, with the version of the help
desk that took the dump or a newer one.

- **Into a fresh install**, on another host or on this one: copy the dump out of the dumps'
  volume ([dumps.md](../deploy/compose/dumps.md#listing-them-and-copying-them-off-the-host)),
  then [install](#install) with the profile `db` as far as the settings in `.env`, copy the dump
  into the install's directory, and restore it with the commands of
  [Restoring into a fresh install](../deploy/compose/dumps.md#restoring-into-a-fresh-install),
  which write the database's password, restore and start. The agents sign in with the passwords
  they had. On the same host, the fresh install would find the old one's volumes, named after
  the project, with a database that the new password does not open: give it a
  `COMPOSE_PROJECT_NAME` of its own, with its own `HD_HTTP_PORT` and `HD_SUBNET`
  ([The settings](#the-settings)), or remove the old install first, once its dumps are copied
  off, with `docker compose down -v` in its directory.
- **Into a fresh install on an existing database**: install
  [without the profile `db`](#with-an-existing-database) as far as its settings and
  `secrets/db_password`, on a database the DBA has just created, and restore the dump with the
  last commands of
  [Restoring into an existing database](../deploy/compose/dumps.md#restoring-into-an-existing-database).
- **Into the install it came from**, such as to go back to the dump of an upgrade: stop it, remove
  the database's volume, and restore the dump copied into its directory, as
  [Upgrades](#upgrades) does to go back. On an existing database, the DBA drops the database and
  creates it again in place of the volume's removal, as
  [Restoring into an existing database](../deploy/compose/dumps.md#restoring-into-an-existing-database)
  says.

## Podman

`podman compose` runs an external compose provider: Docker Compose (`docker-compose`) when it is
installed, else the Python `podman-compose`. The install needs Docker Compose 2.20.2 or later
(`podman compose version` prints the one it runs); `podman-compose` has not been tried. The
trial, the install, the first steps, an upgrade, a restore into a fresh install and the move to
Kubernetes have been carried out as this page gives them with Podman 5.8 on Windows, in its
rootful WSL machine, with Docker Compose 5.1.4, in Git Bash after `export MSYS_NO_PATHCONV=1`
([Prerequisites](#prerequisites)): every command is the same with `podman` in place of `docker`,
`podman compose` for `docker compose` and `podman volume rm` for `docker volume rm`. What to
know with Podman:

- **Warnings about the optional secrets.** `up` warns `secret file hd_imap_url does not exist`,
  and so for each optional secret that `.env` does not name, and for each authority's
  certificate (`hd_database_ca`, `hd_mail_ca`) that it does not name: each is mounted from
  `/dev/null` ([Secrets of the Compose install](../deploy/compose/secrets/README.md)), and nothing
  is missing.
- **An empty volume left by each `down`.** The image of the dumps, PostgreSQL's, declares a
  volume, so `dumps-schedule` gets an anonymous one, which it never writes, and `podman compose
  down` leaves it behind when it removes the container (`down -v` removes it with the rest;
  `run --rm dumps` removes its own). Whether Docker does the same has not been checked.
  `podman volume ls --filter dangling=true` lists it, with any other volume that no container
  uses; remove it by its name with `podman volume rm`. `podman volume prune` would remove the
  install's own volumes too while the install is down, and those of anything else on the host.
- **After a restart of the host**, Podman, which has no daemon, starts the containers again
  (`restart: unless-stopped`) only with its `podman-restart` service enabled: `systemctl enable
  podman-restart.service`, or `systemctl --user enable podman-restart.service` for rootless
  Podman.
- **Rootless Podman** opens no port below 1024: give Caddy others (`HD_CADDY_HTTP_PORT`,
  `HD_CADDY_HTTPS_PORT`), and read in
  [reverse-proxy.md](../deploy/compose/reverse-proxy.md#the-proxys-address-and-hd_subnet) what
  has not been tried with it.
- **On Windows**, `chmod 700 secrets` changes nothing on the Windows file system, and
  `db-password` warns that `secrets/` is not `0700`: keep the install in a directory that only
  you can open.

## Moving to Kubernetes

A Compose install moves to a Kubernetes install of the same version or a newer one, such as the
[latest release](https://github.com/manustars/appticket/releases/latest) (`<version>` below),
with a dump, restored into the database of the chart, in any of its modes
([Choosing the database mode](kubernetes.md#choosing-the-database-mode)), and with the same
secrets. The agents then sign in with the passwords they had, and everything the help desk holds
comes along: it is all in the database. In this order:

1. Prepare the Kubernetes install as [Installing on Kubernetes](kubernetes.md) says, with the
   Compose install's secrets in the Secrets of [Secrets to create](kubernetes.md#secrets-to-create).
   In the Compose install's directory, for the files that its `secrets/` holds:

   ```sh
   kubectl create namespace helpdesk
   kubectl -n helpdesk create secret generic hd-mail \
     --from-file=imap-url=secrets/imap_url --from-file=smtp-url=secrets/smtp_url
   kubectl -n helpdesk create secret generic hd-oidc \
     --from-file=client-secret=secrets/oidc_client_secret
   kubectl -n helpdesk create secret generic hd-portal-oidc \
     --from-file=client-secret=secrets/portal_oidc_client_secret
   kubectl -n helpdesk create secret tls hd-tls \
     --cert=secrets/tls_certificate --key=secrets/tls_key
   kubectl -n helpdesk create secret generic hd-mail-ca --from-file=ca.crt=secrets/mail_ca
   kubectl -n helpdesk create secret generic hd-database-ca \
     --from-file=ca.crt=secrets/database_ca
   ```

   The core removes the whitespace around a secret, such as a file's final newline, from a
   Secret as from a file. Name the Secrets in `my-values.yaml`, with the Ingress at the host of
   `HD_PUBLIC_URL` serving the certificate of `files` ([HTTPS](kubernetes.md#https) has the
   other ways):

   ```yaml
   core:
     mail:
       imap:
         existingSecret: hd-mail
       smtp:
         existingSecret: hd-mail
     oidc:
       existingSecret: hd-oidc
     portalOidc:
       existingSecret: hd-portal-oidc
   ingress:
     enabled: true
     host: helpdesk.example.com
     tls:
       secretName: hd-tls
   ```

   `secrets/db_password` is the password of the Compose install's database. The chart generates
   that of its own PostgreSQL, and CloudNativePG that of its cluster; with `external`, the
   password of the database the chart is given goes in the database password Secret of
   [Secrets to create](kubernetes.md#secrets-to-create), which is that file when the Compose
   install already ran on that database. The other settings of `.env` become these values
   ([`values.yaml`](../deploy/chart/values.yaml) documents each):

   | `.env` | `my-values.yaml` |
   |---|---|
   | `HD_PUBLIC_URL` | `core.publicUrl`, or nothing when it is `https://` and `ingress.host` |
   | `HD_FRAME_ANCESTORS` | `core.frameAncestors`, a list with one site per entry |
   | `HD_MAIL_FROM`, `HD_MAIL_FROM_NAME` | `core.mail.from`, `core.mail.fromName` |
   | `HD_IMAP_POLL_SECONDS`, `HD_IMAP_IMPORT_EXISTING` | `core.mail.pollSeconds`, `core.mail.importExisting` |
   | `HD_MAIL_MAX_MESSAGE_BYTES` | `core.mail.maxMessageBytes` |
   | `HD_SIGN_IN_FAILURES`, `HD_SIGN_IN_WINDOW_SECONDS`, `HD_SIGN_IN_LINKS_PER_DOMAIN` | `core.signIn.failures`, `core.signIn.windowSeconds`, `core.signIn.linksPerDomain` |
   | `HD_SESSION_IDLE_MINUTES`, `HD_SESSION_MAX_HOURS` | `core.session.idleMinutes`, `core.session.maxHours` |
   | `HD_TRUSTED_PROXIES` | `core.signIn.trustedProxies`, with the addresses of the ingress controller's pods rather than `HD_SUBNET` ([Failed sign-ins](kubernetes.md#failed-sign-ins)) |
   | `HD_OIDC_ISSUER`, `HD_OIDC_CLIENT_ID`, `HD_OIDC_LABEL`, `HD_OIDC_AUTHORIZED_GROUP`, `HD_OIDC_GROUP_CLAIM` | `core.oidc.issuer`, `clientId`, `label`, `authorizedGroup`, `groupClaim` |
   | `HD_PORTAL_OIDC_ISSUER`, `HD_PORTAL_OIDC_CLIENT_ID`, `HD_PORTAL_OIDC_LABEL`, `HD_PORTAL_OIDC_AUTHORIZED_GROUP`, `HD_PORTAL_OIDC_GROUP_CLAIM` | `core.portalOidc.issuer`, `clientId`, `label`, `authorizedGroup`, `groupClaim` |
   | `HD_LOG` | `core.log` |
   | `HD_DUMPS_TIME`, `HD_DUMPS_KEEP`, `HD_DUMPS_IMAGE_TAG` | `dumps.schedule`, a cron expression in the cluster's time zone (`"30 2 * * *"` for 02:30), `dumps.keep`, `dumps.image.tag` |
   | `HD_DATABASE_HOST`, `HD_DATABASE_PORT`, `HD_DATABASE_NAME`, `HD_DATABASE_USER`, `HD_DATABASE_SSLMODE` | with `external` only: `postgresql.external.host`, `port`, `name`, `user`, and `core.database.sslMode` |
   | `HD_DATABASE_CA` | with `external` only: `core.database.ca.existingSecret`, the Secret `hd-database-ca` above |
   | `HD_MAIL_CA` | `core.mail.ca.existingSecret`, the Secret `hd-mail-ca` above |

   The others are the Compose install's own and have no value in the chart: `HD_VERSION`, whose
   place `--version` takes, `COMPOSE_*`,
   `HD_HTTP_ADDRESS`, `HD_HTTP_PORT`, `HD_SUBNET`, the Caddy settings (`HD_HTTPS_CERTIFICATE`,
   `HD_CADDY_*`), whose place the Ingress takes, `HD_GREENMAIL_*` (the chart's test mail server is
   `greenmail.enabled`), the `HD_SECRET_*` lines, whose files the Secrets above hold, and the
   Assistant's, which does not move (below).

2. On the Compose host, stop the core, take a dump and copy it off the volume, with the name the
   dump says it took in place of `hd-20261125T023000Z.dump`:

   ```sh
   docker compose stop core
   docker compose run --rm dumps
   docker compose run --rm -T dumps cat /dumps/hd-20261125T023000Z.dump > hd-20261125T023000Z.dump
   ```

   Anything the help desk does after this is not in the dump: keep the core stopped.

3. Install the chart with the core stopped, and wait for its database. With the chart's own
   PostgreSQL (`standalone`, the default):

   ```sh
   helm install hd oci://ghcr.io/manustars/charts/hd --version <version> \
     -n helpdesk --create-namespace -f my-values.yaml --set core.replicas=0
   kubectl -n helpdesk rollout status statefulset/hd-postgresql --timeout=300s
   ```

   With `cloudnativepg`, wait for the cluster instead
   (`kubectl -n helpdesk wait --for=condition=Ready cluster/hd-db --timeout=600s`); with
   `external`, the database is to be empty, as the DBA created it.

4. Restore the dump, from the machine that holds it, as
   [Restoring a dump from elsewhere](kubernetes.md#restoring-a-dump-from-elsewhere) says.

5. Start the core:

   ```sh
   helm upgrade hd oci://ghcr.io/manustars/charts/hd --version <version> -n helpdesk \
     -f my-values.yaml
   kubectl -n helpdesk rollout status deployment/hd-core --timeout=300s
   ```

Once the agents reach the help desk at its address in the cluster, stop the Compose install for
good with `docker compose down`, which keeps its volumes until you remove them (`docker compose
down -v`). A Compose install on an existing database needs no dump: stop it with `docker compose
down`, and install the chart with `postgresql.mode=external` on the same database
([To a database of your own](kubernetes.md#to-a-database-of-your-own) shows the values).

The add-ons do not move yet. The core keeps each registered with its address under Compose, such
as `http://assistant:8090`, which the cluster does not have: in the cluster, the Assistant's
events would wait undelivered, and the core would not reach the Zabbix and MeshCentral add-ons
for their events and live details. `hd addon set-url` changes an add-on's address, as
[Registering](../sdk/README.md#registering) says, and its token and event secret stay those of
its files in `secrets/`.
