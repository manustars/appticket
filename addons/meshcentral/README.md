# MeshCentral add-on

The MeshCentral add-on connects the help desk to a [MeshCentral](https://meshcentral.com) server.
It reads MeshCentral's device groups and sends them to the core as the **name list** of its
system, so that agents who manage customers pick a customer's external references from MeshCentral's
groups rather than typing them. It reads MeshCentral through its control channel
(`control.ashx`), signed in with a login token of an account of its own, and never with the
server login key. What MeshCentral offers and how it behaves is in
[docs/research/meshcentral.md](../../docs/research/meshcentral.md).

This first part of the add-on lists the groups and reports the conflicts below; it does not yet
supply MeshCentral's devices to the catalog.

## What it does

At startup and every few minutes (`sync.interval_minutes`), or later after a failure (see *When
it fails* below), the add-on:

1. opens a session on MeshCentral's control channel with its login token, and reads the device
   groups its account sees: those it is linked to, whatever its rights on them;
2. sends their names to the core as the name list of its system (`meshcentral.system`,
   `MeshCentral` by default). MeshCentral does not nest groups, so every name is at the top. Names
   are trimmed, and two groups whose names differ only in case are listed once, spelled as the
   first in name order. A group whose name the core cannot list (blank, with a control character
   or longer than 255 characters) is left out, with a warning in the log;
3. reports as **conflicts**, in the add-on's state, the devices of groups that share their name
   with another group, ignoring case. The one name it lists cannot tell those groups apart, so
   none of their devices is imported or updated until the groups have different names. Each
   conflict has a sentence in English and Italian, such as *The device nas-01 is in the device
   group Offices, and another device group has the same name, ignoring case. It is neither
   imported nor updated: give the groups different names in MeshCentral.*

When MeshCentral cannot be read, or refuses the login token, the round stops and sends nothing:
the name list and the conflicts the core holds stay as they were, and the error is in the log.
The core keeps the latest name list also while the add-on is switched off.

**When it fails.** MeshCentral blocks the whole address range a client comes from after 10 failed
logins in 10 minutes (`settings.maxInvalidLogin`; its `blocking` can make it the address alone,
or the user name), which would lock out every client at the add-on's address, so the add-on
waits before trying again:

- **MeshCentral refuses the login** (`noauth` for a wrong, revoked or expired login token or a
  locked account; `banned` while it blocks the address, `locked` while it blocks the user name;
  `notools` for an account with the server right *No Tools*; `expired` for an expired web
  session, which the add-on does not use; or *Two-factor authentication required*, see below):
  the error in the log says what to fix, and the add-on tries again after 15 minutes, never
  sooner.
- **MeshCentral cannot be reached** (no connection, a failed TLS handshake, no answer in time):
  it tries again after 1 second, then twice as long each time, up to 5 minutes.
- Anything else, such as an answer it cannot read: the next round comes after the interval.

Each wait, the interval included, counts from the end of a round. A stop signal (Ctrl-C, or a
container's SIGTERM) lets a round in progress finish, and ends any wait at once.

**Domains it does not work on.** The add-on refuses a MeshCentral domain that sets
`maxDeviceView`, whose paging hides devices and their events from a session, or `loginKey`,
which would put its shared key into every link to MeshCentral agents see. It says so in its log,
runs no round on it, and looks again every 15 minutes, so that it starts once the domain changes.

**Rights beyond what it needs.** At each round the add-on warns in its log when its account has
MeshCentral server rights (`siteadmin`), or rights beyond Device Details on a device group or a
device: a login token holds every right of its account. Bits that only restrict, such as *No New
Groups* among the server rights or *No Terminal* on a group, are no reason for a warning. Set up
as below, it warns about nothing. Rights the account has through a user group are not checked.

## Setting up MeshCentral

The add-on needs MeshCentral **1.1.57** or later; it is tested against 1.3.2. Its account is used
for reading only, so give it no more rights than below. The commands use MeshCentral's `meshctrl`
(`node meshctrl.js` in MeshCentral's folder) as an administrator; the web UI does the same.

1. **A dedicated account with no server rights.** Do not make it an administrator, nor give it
   any server permission (`siteadmin`):

   ```sh
   node meshctrl.js --url wss://meshcentral.example.com --loginuser admin --loginpass … \
     AddUser --user hd-addon --pass …
   ```

   An account with *No Tools* (server right `0x80`) is refused on the control channel, and a full
   administrator sees every group, so leave both off.
2. **The right Device Details alone on each device group customers are known by.** Visibility
   needs no right: a link to
   the group lists it and its devices. Device Details (`0x100000`) is what later reading a device's
   system information needs. `meshctrl AddUserToDeviceGroup` cannot grant it without full rights,
   so give it with MeshCentral's `addmeshuser` command, which `grant-device-details.js` (in this
   folder) sends for each group, signed in as an administrator of the groups:

   ```sh
   node meshctrl.js --url wss://meshcentral.example.com --loginuser admin --loginpass … \
     ListDeviceGroups --json          # each group's id, such as mesh//…
   MC_URL=wss://meshcentral.example.com/ MC_USER=admin MC_PASSWORD=… \
   NODE_PATH=<MeshCentral's folder>/node_modules \
     node grant-device-details.js user//hd-addon 'mesh//…' 'mesh//…'
   ```

   Add `MC_CA=<file>` when MeshCentral's certificate is its own (see below). In the web UI, the
   permissions of a user on a group have a *Device Details* checkbox that does the same: check it
   alone. Give no other group right: the add-on needs none, and Full Rights would also show it
   BitLocker recovery keys.
3. **A login token of that account.** Sign in as the account (*My Account → Login Tokens*), or
   with `meshctrl` as the account itself, since MeshCentral makes a token only for the account
   signed in:

   ```sh
   node meshctrl.js --url wss://meshcentral.example.com --loginuser hd-addon --loginpass … \
     LoginTokens --add "help desk" --expire 0
   ```

   It prints the token's user (`~t:…`) and password once: they are the add-on's
   `HD_MESHCENTRAL_LOGIN_TOKEN_USER` and `HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD`. A token signs in
   with all the rights of its account, which is why the account has so few. `--expire` is in
   minutes, `0` for never; a token that expires stops the add-on at its next session.

**A domain with `force2factor`.** When the domain sets `passwordRequirements.force2factor`, an
account without a second factor gets in but is answered nothing (*Two-factor authentication
required*). Set up a second factor once on the add-on's account, such as an authenticator app,
signed in as the account in the web UI; its login token then signs in without it.

**Cutting the add-on off.** Revoking its login token, or the token expiring, does not end the
session the add-on already has open: MeshCentral checks a token only when a session opens. To cut
its access at once, revoke the token and restart the add-on, or lock the account in MeshCentral.

**TLS.** The add-on verifies MeshCentral's certificate against the public roots. When MeshCentral
uses its own certificate, as it does unless given another, also trust its root certificate
(`meshcentral-data/root-cert-public.crt` on the server) with `meshcentral.ca_file`. There is no
setting that turns verification off.

## Registering it on the core

```sh
hd addon add meshcentral --url http://127.0.0.1:8092 \
  --scope directory:read --scope names:write --scope conflicts:write
```

`names:write` and `conflicts:write` send the two lists; `directory:read` lets `check` read who
covers each name. The add-on serves nothing to the core yet, so the URL is not called. The command
prints the add-on's token, its `HD_MESHCENTRAL_TOKEN`.

## Configuration

A TOML file named by `HD_MESHCENTRAL_CONFIG` (`meshcentral.toml` in the working directory by
default); [`meshcentral.example.toml`](meshcentral.example.toml) shows every setting. A setting
the add-on does not know refuses the file, so a misspelt one is never ignored.

| Setting | Meaning |
|---|---|
| `core.url` | The core's base URL. |
| `meshcentral.url` | The address of MeshCentral's domain, `https://` only: `https://<server>/` for the default domain, or `https://<server>/<domain>/`. |
| `meshcentral.system` | The system's name as external references name it (default `MeshCentral`). |
| `meshcentral.ca_file` | A file of PEM certificates trusted besides the public roots, such as MeshCentral's root certificate. |
| `meshcentral.timeout_seconds` | How long each step of a session with MeshCentral may take (default 30). |
| `sync.interval_minutes` | Minutes between two rounds, besides the one at startup (default 5). |

The secrets are not in the file. Each is given in its variable, or read from the file its
`_FILE` variant names (such as a mounted secret), not both; a `.env` file in the working
directory or a parent is read too.

| Variable | Holds |
|---|---|
| `HD_MESHCENTRAL_TOKEN` | The add-on's token on the core, printed by `hd addon add`. |
| `HD_MESHCENTRAL_LOGIN_TOKEN_USER` | The login token's user, `~t:…`. |
| `HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD` | The login token's password. |

`HD_MESHCENTRAL_LOG` sets what it logs (a `tracing` filter, default `info`).

## Checking the connection

`hd-meshcentral check` says whether the add-on gets into MeshCentral, which device groups its
account sees, and who covers each name, from the customers' external references; it writes
nothing.

```text
The add-on gets into MeshCentral at https://meshcentral.example.com/ as hd-addon.
Its account sees 4 device groups, listed as 3 names of the system MeshCentral:
- "Brightfield offices": covered by Brightfield.
- "Lab": not covered: no customer has it.
- "Shared", the name of 2 device groups: covered by Harbor Lane; their devices are conflicts, neither imported nor updated, until the groups have different names.
```

When its account has more rights than it needs, it lists them after the first line. When it does
not get in, it says why and what to fix, and exits with an error: MeshCentral unreachable, a
certificate it does not trust, the login token refused (`noauth` for a wrong, revoked or expired
one), or a domain it does not work on.

## Development

The add-on's ignored tests run against the test MeshCentral of the root `compose.yaml` (the
profile `meshcentral`) and the real core; [docs/development.md](../../docs/development.md) says
how to start it and copy its root certificate out:

```sh
cargo build -p hd-core
HD_TEST_MESHCENTRAL_CA_FILE=target/meshcentral-root.pem \
  cargo test -p hd-meshcentral -- --include-ignored
```

They reach MeshCentral at `HD_TEST_MESHCENTRAL_URL` (default `https://127.0.0.1:55443`) as its
administrator `admin` (`HD_TEST_MESHCENTRAL_ADMIN_PASSWORD`, default the one of `compose.yaml`),
and the database server at `DATABASE_URL`. Each test makes its own account, login token, device
groups and agentless devices, named after a prefix of its own, and removes them. The tests of
the domains the add-on refuses use the domains `paged`, `keyed` and `twofactor` of the test
MeshCentral. Only one test tries a wrong login token: MeshCentral blocks an address after ten
failed logins in ten minutes. The waits after a refusal and the network backoff are tested
without MeshCentral, on the add-on's schedule alone.
