# Secrets of the Compose install

The passwords, the mail servers' URLs and the tokens of the install are files in this directory,
one secret per file, and never in `.env`. `compose.yaml` mounts each into the containers that
read it, at `/run/secrets/<file>`, and gives the core and the add-ons its path in the matching
`_FILE` variable ([Secrets from files](../../../docs/external-database.md#secrets-from-files));
the bundled PostgreSQL reads its password through `POSTGRES_PASSWORD_FILE`. Compose shows the
files' paths, never their content: neither `docker compose config` nor `docker inspect` holds a
secret.

| File | Holds | Needed |
|---|---|---|
| `db_password` | The password of `HD_DATABASE_USER`. | Always. |
| `imap_url` | `HD_IMAP_URL`, the mailbox the core reads. | To read messages, with `HD_SECRET_IMAP_URL` in `.env`. |
| `smtp_url` | `HD_SMTP_URL`, the server the core sends through. | To send replies, with `HD_SECRET_SMTP_URL` in `.env`. |
| `oidc_client_secret` | `HD_OIDC_CLIENT_SECRET`. | To sign in through OpenID Connect, with `HD_SECRET_OIDC_CLIENT_SECRET` in `.env`. |
| `assistant_token` | The token `hd addon add` printed. | With the profile `assistant`. |
| `assistant_event_secret` | The event secret `hd addon add` printed. | With the profile `assistant`. |
| `assistant_api_key` | `HD_ASSISTANT_API_KEY`, the model service's key. | For a provider that takes one, with `HD_SECRET_ASSISTANT_API_KEY` in `.env`. |
| `zabbix_token` | The token `hd addon add zabbix` printed. | With the profile `zabbix`. |
| `zabbix_event_secret` | The event secret `hd addon add zabbix` printed. | With the profile `zabbix`. |
| `zabbix_api_token` | The API token of the Zabbix add-on's user in Zabbix. | With the profile `zabbix`. |
| `zabbix_webhook_secret` | The webhook's secret, which Zabbix's media type sends. | With the profile `zabbix`. |
| `meshcentral_token` | The token `hd addon add meshcentral` printed. | With the profile `meshcentral`. |
| `meshcentral_event_secret` | The event secret `hd addon add meshcentral` printed. | With the profile `meshcentral`. |
| `meshcentral_login_token_user` | The user (`~t:…`) of the login token of the MeshCentral add-on's account. | With the profile `meshcentral`. |
| `meshcentral_login_token_password` | That login token's password. | With the profile `meshcentral`. |
| `meshcentral_ca` | MeshCentral's own root certificate, in PEM. | For a MeshCentral whose HTTPS certificate is its own, with `HD_MESHCENTRAL_CA` in `.env`. |
| `tls_certificate` | The certificate Caddy serves, followed by its chain, in PEM. | With the profile `https` and the certificate `files`, with `HD_SECRET_TLS_CERTIFICATE` in `.env` ([reverse-proxy.md](../reverse-proxy.md)). |
| `tls_key` | Its private key, in PEM. | The same, with `HD_SECRET_TLS_KEY` in `.env`. |
| `database_ca` | The certificate of the authority that issued the database's, in PEM. | For an existing database whose certificate comes from an authority of one's own, with `HD_DATABASE_CA` in `.env`. |
| `mail_ca` | The certificate of the authority that issued the mail servers', in PEM. | For mail servers whose certificates come from an authority of one's own, with `HD_MAIL_CA` in `.env`. |

The three certificates of authorities are not secrets, but are kept and mounted as the secrets are:
the core is told of them in `HD_DATABASE_CA_FILE` and `HD_MAIL_CA_FILE`, the dumps of the
database's in `HD_DATABASE_CA_FILE`
([A private authority](../../../docs/external-database.md#a-private-authority)), and the
MeshCentral add-on of MeshCentral's in `HD_MESHCENTRAL_CA_FILE`.

A file holds the value alone; the surrounding whitespace, such as a final newline, is removed. The
optional files are used only when `.env` names them (the `HD_SECRET_*` lines of `.env.example`,
and `HD_DATABASE_CA`, `HD_MAIL_CA` and `HD_MESHCENTRAL_CA`):
Compose cannot start a container whose secret's file is missing, so for a secret `.env` does
not name `compose.yaml` mounts `/dev/null` instead and gives the service no `_FILE` variable.

The add-ons' required files, which registering them on the running core gives, come before
their profiles ([The add-ons](../../../docs/compose.md#the-add-ons)).

## Permissions

The directory belongs to the user that runs Compose, and only that user can open it; the files in
it are readable by everyone:

```sh
chmod 700 secrets
chmod 644 secrets/*
```

A clone or an unpacked archive gives the directory the usual mode (`755`): `chmod 700` it before
writing the first secret. The files must be readable by everyone because the containers read
them as users of their own, not as the user that runs Compose: the core and the add-ons as
10001, PostgreSQL as 999 (as root first), the dumps as root without any capability, Caddy as a
root with no right to bypass a file's mode. Compose mounts each file on its own, so a container
never goes through the directory, and no other user of the host can.

A file written with the usual `umask` (`022`) is `644` already:

```sh
printf '%s\n' 'imaps://helpdesk:password@mail.example.com/INBOX' > secrets/imap_url
```

A secret is read when its service starts. After changing one, recreate the service:
`docker compose up -d --force-recreate core` (or `assistant`, `zabbix` or `meshcentral`).

## The database's password

With the profile `db`, run once before the first start, after closing the directory:

```sh
chmod 700 secrets
docker compose run --rm db-password
```

The second command writes a random password to `db_password`, belonging to the same user as the
directory, and the bundled PostgreSQL is created with it. Run again, it keeps the file there; it
warns when the directory is not `700`. Keep the file as long as the volume `db-data`: the
database keeps the password it was created with, and a new file does not change it.

Without the profile `db`, write the password of the existing database's user to `db_password`
([docs/external-database.md](../../../docs/external-database.md)).

## The Assistant's token and event secret

Registering the Assistant on the core prints both once; write them to their files:

```sh
docker compose exec -T core hd addon add assistant --url http://assistant:8090 \
  --event message.received --event ticket.opened \
  --scope directory:read --scope tickets:read --scope proposals:write > secrets/addon.txt
sed -n 's/^token: //p' secrets/addon.txt > secrets/assistant_token
sed -n 's/^event secret: //p' secrets/addon.txt > secrets/assistant_event_secret
rm secrets/addon.txt
```

Set the model service in `.env` (`HD_ASSISTANT_MODEL_PROVIDER`, `HD_ASSISTANT_MODEL`, and for a
provider that takes a key, its file, `secrets/assistant_api_key`, named in
`HD_SECRET_ASSISTANT_API_KEY`), without which the Assistant stops at startup
([the Assistant's README](../../../addons/assistant/README.md#configuration) lists the
providers). Then add `assistant` to `COMPOSE_PROFILES` in `.env` and start it with
`docker compose up -d`.

## The Zabbix add-on's secrets and configuration

Registering the Zabbix add-on on the core prints its token and event secret once; write them to
their files, with the API token of the add-on's user in Zabbix and a webhook secret of your own,
which Zabbix's media type sends ([the add-on's README](../../../addons/zabbix/README.md#setting-it-up-in-zabbix)):

```sh
docker compose exec -T core hd addon add zabbix --url http://zabbix:8091 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write \
  --scope tickets:read --scope tickets:write --event ticket.state_changed > secrets/addon.txt
sed -n 's/^token: //p' secrets/addon.txt > secrets/zabbix_token
sed -n 's/^event secret: //p' secrets/addon.txt > secrets/zabbix_event_secret
rm secrets/addon.txt
printf '%s\n' 'API-TOKEN-MADE-IN-ZABBIX' > secrets/zabbix_api_token
openssl rand -hex 32 > secrets/zabbix_webhook_secret
```

Its settings are the file `zabbix.toml` beside `compose.yaml`, which is not a secret: copy
[`zabbix.example.toml`](../zabbix.example.toml) to it, set the Zabbix frontend's URL, the help
desk's address and an asset kind on the help desk's list (a new help desk starts with Desktop,
Laptop, Network device, Printer and Server; [First steps](../../../docs/deploy.md#first-steps)),
and make it readable by every user (`chmod 644 zabbix.toml`).
Then add `zabbix` to `COMPOSE_PROFILES` in `.env` and start it with `docker compose up -d`.

Zabbix's media type, which Zabbix imports, is not in this install's files: it is
[`zabbix-media-type.yaml`](../../../addons/zabbix/zabbix-media-type.yaml) of the repository, at
this version's tag, which
[Setting it up in Zabbix](../../../addons/zabbix/README.md#setting-it-up-in-zabbix) has you
download.

## The MeshCentral add-on's secrets and configuration

Registering the MeshCentral add-on on the core prints its token and event secret once; write them
to their files, with the user and password of the login token of the add-on's own MeshCentral
account ([the add-on's README](../../../addons/meshcentral/README.md#setting-up-meshcentral)),
never MeshCentral's server login key:

```sh
docker compose exec -T core hd addon add meshcentral --url http://meshcentral:8092 \
  --scope directory:read --scope catalog:write --scope names:write \
  --scope conflicts:write > secrets/addon.txt
sed -n 's/^token: //p' secrets/addon.txt > secrets/meshcentral_token
sed -n 's/^event secret: //p' secrets/addon.txt > secrets/meshcentral_event_secret
rm secrets/addon.txt
printf '%s\n' '~t:LOGIN-TOKEN-USER' > secrets/meshcentral_login_token_user
printf '%s\n' 'LOGIN-TOKEN-PASSWORD' > secrets/meshcentral_login_token_password
```

Its settings are the file `meshcentral.toml` beside `compose.yaml`, which is not a secret: copy
[`meshcentral.example.toml`](../meshcentral.example.toml) to it, set MeshCentral's address as the
add-on reaches it and as agents' browsers do, and an asset kind on the help desk's list, as for
the Zabbix add-on, and make it readable by every user (`chmod 644 meshcentral.toml`). When
MeshCentral's HTTPS certificate is its own, as it is unless given another, copy its root
certificate (`meshcentral-data/root-cert-public.crt` on its server) to `secrets/meshcentral_ca`
and name it in `.env`
(`HD_MESHCENTRAL_CA=./secrets/meshcentral_ca`), which gives it to the add-on in
`HD_MESHCENTRAL_CA_FILE`; `meshcentral.toml` then has no `ca_file`, which the add-on refuses
beside it.
Then add `meshcentral` to `COMPOSE_PROFILES` in `.env` and start it with `docker compose up -d`;
only the core reaches it, at `http://meshcentral:8092`, and no port of it is published on the
host.

The script that gives the add-on's MeshCentral account its right on the device groups, run on
MeshCentral's server, is not in this install's files either: it is
[`grant-device-details.js`](../../../addons/meshcentral/grant-device-details.js) of the
repository, at this version's tag, which
[Setting up MeshCentral](../../../addons/meshcentral/README.md#setting-up-meshcentral) has you
download.
