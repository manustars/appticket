# MeshCentral: what the add-on can rely on

Research for issue #9 (the MeshCentral add-on). Primary sources only: MeshCentral's source at
commit [`f606944`][head] (27 November 2026, four commits after tag `1.3.2`; every source link in sections 1 to 8
points at that commit, so the line numbers hold, while section 9 points at tag `1.3.2`), its documentation at docs.meshcentral.com, and
the container image's own README and build files. Claims that rest on reading code nobody ran
here are marked **(source only)**, and claims not settled at all are marked **unconfirmed**.

The spike of issue #134 then ran `ghcr.io/ylianst/meshcentral:1.3.2-slim` (image revision
`01f2d97`, which is tag `1.3.2`) under Podman 5.8.2. Claims it checked against that running server
are marked **(run)**, after the claim. The image's code differs from `f606944` in four files only
(`agents/meshcore.js`, `meshcentral.js`, `views/default.handlebars`, `views/default3.handlebars`),
and the one change in `meshcentral.js` keeps its line count. No **(run)** claim rests on the
other three files, so the links behind those claims point at the code that ran. Section 8 holds
the recipe that brings up the test MeshCentral, and section 8.1 the commands behind the other
**(run)** claims. Both were run, and the recipe was rerun from a clean state (no container, volume
or network left) and passed.

## Answers in brief

1. **Authentication.** A non-browser client opens `wss://<server>/<domain path>control.ashx` and
   sends `x-meshauth: base64(user),base64(password)[,base64(2FA code)]` with the upgrade request,
   as `meshctrl.js` does. A *login token* of an account ("My Account" → Login Tokens, or the
   `createLoginToken` command) is a generated username `~t:…` plus a password. It goes in the same
   header, logs in as that account with all of the account's rights, skips 2FA, and expires after
   the minutes chosen at creation (or never, with `0`). Expiry and revocation are checked only
   when a session connects: an open session keeps working after either **(run)**. The *server
   login key* (`--logintokenkey`, `--loginkey` in meshctrl) is something else: it signs cookies
   for **any** account. The add-on must never use it.
2. **Least privilege.** Visibility comes from having a link to the device group at all: a link
   with rights `0` already lists the group and its devices. `getsysinfo` (where serial numbers
   live) needs the right **Device Details** (`0x00100000`). So the add-on's account should be
   linked to each mapped group with `rights = 0x00100000` and nothing else, hold no site rights,
   and not have the site right `0x80` ("no tools"), which refuses tool connections. A login token
   cannot be scoped further than its account. Token logins skip the account's 2FA, but in 1.3.2 the
   domain policy `force2factor` still blocks an account that has no second factor set up.
3. **Listing.** `{"action":"meshes"}` lists the groups; `{"action":"nodes"}` (optionally with
   `meshid`) lists the devices. A node has `_id: "node/<domain>/<64 chars of base64 with @ for +
   and $ for />"`, `name`, `rname`, `osdesc`, `ip`, `icon`, `agent{ver,id,caps}`, and live
   `conn`/`pwr`/`agct`. Last connection time and address come from a separate record
   (`lastconnect`/`lastconnects`, or `getDeviceDetails`). Serial numbers come from `getsysinfo` →
   `hardware.identifiers`, which exists only after the MeshAgent has reported. `chassis_serial`
   is **Windows only**, and only since 1.1.57. Linux reports `bios_serial` (DMI
   `product_serial`) and `board_serial`, macOS only `board_serial`. The add-on's rule, an order
   per operating system with placeholder values discarded, is settled in #141.
4. **Events.** These arrive wrapped as `{"action":"event","event":{…}}`: `addnode`, `changenode`,
   `removenode`, `nodemeshchange` (moved between groups), `nodeconnect` (`conn`/`pwr`, with
   `conn: 0` when the device goes offline), `sysinfohash` (new system info, so fetch it again),
   `deletemesh`, and `meshchange`. A session subscribes to its own links, so it gets only the
   events of its groups. Nothing is replayed: after a reconnect the client lists everything again
   and compares.
5. **Links.** `https://<server>/<domain path>?gotonode=<id>&viewmode=11|12|13` (11 = Desktop,
   12 = Terminal, 13 = Files). `<id>` is the third segment of the node id, **not
   percent-encoded** (the page does not decode it and drops values containing `%`), or the
   96-character hex form of it, which is URL-safe. The link uses the agent's own browser session.
   If there is none, the query survives the login page.
6. **Testing.** Image `ghcr.io/ylianst/meshcentral:<version>` (for example `1.3.2`; also
   `latest`, plus `-slim`/`-mongodb`/`-postgresql`/`-mysql`/`-debian` variants). It runs from
   `config.json` in `/opt/meshcentral/meshcentral-data`. Accounts come from one-shot runs of
   `--createaccount … --pass …` and then `--adminaccount …`, before the first start, and
   everything else from control.ashx commands **(run)**. There are three ways to get a device:
   - an agentless "local device" (group type 3, `addlocaldevice`): cheap, but no OS, no system
     info, no serial and no online state **(run)**;
   - seeding the database with `--dbimport` (node, system-info and last-connection records with a
     chosen serial; no online state). It works with hand-written records, while `--dbmerge`
     drops devices **(run)**;
   - a real Linux MeshAgent in a container with `-connect`: online state, OS and real DMI serials,
     and its device disappears (`removenode`) when it stops.
   The first two suffice for CI, and the recipe in section 8 brings up one device of each. The
   third still needs a spike.
7. **Versions.** Login tokens date from about 0.8.13, Device Details from about 0.8.86, and
   `chassis_serial` from 1.1.57. `force2factor` blocking token sessions is new in 1.3.2. Default
   agent binaries are downloaded from GitHub since 1.3.0. Recommended minimum: **1.1.57**; test
   against a pinned **1.3.2**.

## 1. Connecting to `control.ashx`

**Route.** `control.ashx` is mounted under each domain's URL
([webserver.js#L7648-L7672][ws-control]). The domain URL is `/` for the default domain, or
`/<domainid>/` when the domain has no DNS name of its own ([meshcentral.js#L1615][mc-domainurl]).
Before it authenticates, the route checks two things:

- **Origin.** A request without an `Origin` header passes ("this is a desktop app"). A request
  with one must match the server name or `allowedOrigin` ([webserver.js#L6849-L6857][ws-origin]).
  A Rust WebSocket client sends no Origin unless told to.
- **URL key.** If the domain sets `loginKey`, the `?key=` URL parameter must match it, or the
  route closes with `nokey` ([webserver.js#L7656][ws-control]). This is a shared "3FA" URL
  secret, not a credential. With `loginKey` set (commands in section 8.1, B):
  - control.ashx without the key answers `{"action":"close","cause":"noauth","msg":"nokey"}` and
    closes, before any authentication; with `?key=<key>` the same login succeeds **(run)**. The
    refusal does not count as a failed login, since the branch never calls `setbadLogin`
    **(source only)**.
  - `serverinfo` says nothing about the key: its keys are the same as on a domain without one
    **(run)**.
  - Web pages answer `404` without the key, and `health.ashx` answers `ok` either way
    ([webserver.js#L7645][ws-health]) **(run)**.
  - So a client tells a `loginKey` domain only by being refused with `msg: "nokey"`. The `cause`
    alone (`noauth`) is the same as for wrong credentials.

**How a tool authenticates.** `PerformWSSessionAuth` ([webserver.js#L9359][ws-wsauth]) accepts,
in this order:

- `?user=&pass=[&token=]` in the URL ([#L9408][ws-wsauth-query]);
- an encrypted cookie in `?auth=` with a 60-minute timeout ([#L9529-L9555][ws-wsauth-cookie]);
- the `x-meshauth` header ([#L9558-L9660][ws-wsauth-header]): comma-separated base64 values
  `user,password` or `user,password,2FA code`, any other count being refused (`noauth-2c`);
- then an existing web session cookie.

`x-meshauth: *` asks instead for "inner" authentication, which signs with the server's TLS
certificate; that is for MeshCentral's own tools ([webserver.js#L9169][ws-inner]). Use the
header: the URL form puts the secret into proxy and access logs.

**Reference client.** `meshctrl.js` `serverConnect()` ([meshctrl.js#L1365-L1425][mctl-connect]):

- appends `control.ashx` to `--url` and keeps a `?key=`;
- turns off TLS verification (`rejectUnauthorized: false`);
- with `--loginuser/--loginpass[/--token]`, sends
  `x-meshauth: base64(user),base64(pass)[,base64(token)]`;
- with `--loginkey`, builds an `?auth=` cookie instead (see below).

**After authentication.**

- The server sends `serverinfo` and then `userinfo` unprompted ([meshuser.js#L665-L669][mu-serverinfo]).
  `serverinfo.tlshash` is the SHA-384 of the server's TLS certificate, so the add-on could pin it
  instead of trusting a self-signed certificate blindly. Nothing else arrives until the client
  asks, except `traceinfo` and, for an administrator, `serverwarnings` **(run)**; a client should
  ignore messages it does not expect.
- A refusal is a JSON message `{"action":"close","cause":"noauth"|"banned"|"notools"|"expired"|…,
  "msg":…}` followed by the close.
- Each failed login counts towards `maxInvalidLogin`: by default 10 failures in 10 minutes block
  the source **IP range** ([webserver.js#L11013][ws-maxinvalid], [webserver.js#L11076][ws-setbad])
  **(source only)**.
  The reconnect backoff must therefore stop retrying, or slow right down, on `noauth`, or a wrong
  token will lock out every client at the add-on's address.

**Login tokens (the credential the add-on should use).**

- *Creation.* `{"action":"createLoginToken","name":…,"expire":<minutes, 0 = never>}`
  ([meshuser.js#L5439-L5484][mu-createtoken]) generates `tokenUser = "~t:" + base64(12 random
  bytes)` and `tokenPass = base64(15 random bytes)`, neither containing `+` or `/`. The server
  stores only a salted hash and returns `tokenUser`/`tokenPass` once. The UI offers expiries from
  1 minute to 2 years, or "Unlimited" ([default.handlebars#L14875-L14911][ui-tokendlg]). The
  token is always created for the account of the session that asks: an administrator cannot
  create one for another account. It is refused when the session itself logged in with a token
  through the web form; when the domain sets `passwordRequirements.loginTokens: false`; or when
  that setting is a list that does not name the account or one of its groups.
- *Listing and revoking.* `{"action":"loginTokens"[,"remove":[tokenUser]]}`
  ([meshuser.js#L5402-L5437][mu-logintokens]); in meshctrl,
  `LoginTokens --add <name> [--expire <minutes>]` ([meshctrl.js#L1472][mctl-logintokens]).
- *Use.* `obj.authenticate()` treats any username starting with `~t:` as a token
  ([webserver.js#L610-L637][ws-authenticate]). It looks up the token record and refuses an
  expired one. It then checks the password hash and logs in **as the account that owns the
  token**, refusing only when that account is locked (site right `0x20`).
- *2FA.* `checkUserOneTimePasswordRequired` returns false for token logins
  ([webserver.js#L1120-L1122][ws-2fa]), so a token logs in without a second factor even when the
  account has one. See section 2 for `force2factor`.
- *What a token session cannot do.* The "no account changes" limits (`req.session.loginToken`)
  and the forced logout at expiry (`req.session.expire`) are set only by the **web form** login
  ([webserver.js#L1728-L1732][ws-formtoken]). The `x-meshauth` path records only
  `tokenUser`/`tokenName`, for the event log ([webserver.js#L9636-L9641][ws-wsauth-header]).
  Over control.ashx a token session therefore (commands in section 8.1, A):
  - has the account's full rights, including creating further tokens: a token session's
    `createLoginToken` returned a new token **(run)**;
  - is not cut off when its token is revoked
    ([meshuser.js#L435][mu-handleevent] checks `req.session.loginToken`): after the account's
    password session sent `{"action":"loginTokens","remove":[<tokenUser>]}`, the open session
    still answered `nodes` 80 seconds after it opened **(run)**;
  - is not cut off when its token expires: a session opened with a token of `"expire": 1`
    answered `nodes` 80 seconds later **(run)**;
  - has its expiry checked only when it connects: a new connection with the revoked or the
    expired token got `{"action":"close","cause":"noauth","msg":"noauth-2d"}`, the same refusal
    as a wrong password **(run)**. That branch also counts a failed login (`setbadLogin`,
    [webserver.js#L9655-L9656][ws-wsauth-header]) **(source only)**.
  Least privilege must come from the account, not from the token, and cutting a running add-on off
  takes revoking the token *and* closing its session, for example by restarting the add-on.
  Locking the account does close it: `edituser` with the site right `0x20` dispatches `close` to
  every session of the account (`meshuser.js`, the `edituser` handler), and an open token session
  was closed as soon as the administrator locked its account **(run, #140)**.

**The server login key (never use).** This is a different mechanism that the docs also call
"login token":

- `--logintokenkey` prints the server's `LoginCookieEncryptionKey`
  ([meshcentral.js#L1111][mc-ltk], [#L3984-L3996][mc-showltk]).
- `--logintoken user/<domain>/<name>` prints a cookie `{u, a: 3}` encrypted with that key
  ([meshcentral.js#L3959-L3982][mc-getlt]).
- The server accepts such a cookie in `?auth=` for **any account** named in it, within 60 minutes
  ([webserver.js#L9529-L9545][ws-wsauth-cookie]).
- `meshctrl --loginkey/--loginkeyfile` builds the cookie for whatever `--loginuser` it is given
  ([meshctrl.js#L1398-L1423][mctl-connect]).
- The MeshCtrl guide presents it the same way, as a way to log in as any account without its
  password ([docs: MeshCtrl, section "Login using the server login key"][doc-meshctrl]).

Whoever holds the key is every user. The add-on's configuration should not even have a field for
it.

## 2. Least privilege

**Device group rights** are a bitmask stored on the user's link to the group
([meshuser.js#L40-L65][mu-rights]):

| Bit | Name in code | UI label |
|---|---|---|
| `0x1` | `EDITMESH` | Edit Group |
| `0x2` | `MANAGEUSERS` | Manage Users |
| `0x4` | `MANAGECOMPUTERS` | Manage Devices |
| `0x8` | `REMOTECONTROL` | Remote Control |
| `0x10` | `AGENTCONSOLE` | Console |
| `0x20` | `SERVERFILES` | Server Files |
| `0x40` | `WAKEDEVICE` | Wake |
| `0x80` | `SETNOTES` | Notes |
| `0x2000` | `LIMITEVENTS` | Limit Events |
| `0x4000` | `CHATNOTIFY` | Chat |
| `0x8000` | `UNINSTALL` | Uninstall |
| `0x20000` | `REMOTECOMMAND` | Commands |
| `0x40000` | `RESETOFF` | Reset/Off |
| `0x80000` | `GUESTSHARING` | Sharing |
| `0x100000` | `DEVICEDETAILS` | Device Details |
| `0x200000` | `RELAY` | Relay |
| `0xFFFFFFFF` | `ADMIN` | Full Rights |

`0x100`–`0x10000` and `0x400000`–`0x800000` are restrictions (no input, no terminal, no files,
and so on) that narrow Remote Control.

- **Visibility needs no bit.** `IsMeshViewable` is true as soon as the user, or one of its user
  groups, has *any* link to the group ([webserver.js#L10132-L10161][ws-viewable]).
  `nodes` lists the devices of every viewable group ([meshuser.js#L770-L780][mu-nodes]), and
  `lastconnect` asks only that the device be visible ([meshuser.js#L7135-L7150][mu-lastconnect]).
- **System info needs Device Details.** `getsysinfo` and `getnetworkinfo` answer
  `noinfo: true, result: "Invalid device id"` unless the rights include `0x100000`
  ([meshuser.js#L7013-L7019][mu-getsysinfo], [#L6993][mu-getnetinfo]). `getDeviceDetails` drops
  `sys`/`net` without it ([meshuser.js#L5511-L5514][mu-devdetails]). The UI calls the bit "Device
  Details" ([default.handlebars#L16055][ui-p20details], [#L16302][ui-p20details-set]).
- **The minimum** is a link with `rights = 1048576` (`0x100000`) on each mapped group, and nothing
  else. It can be set through the UI's checkbox, or with
  `{"action":"addmeshuser","meshid":…,"userids":[…],"meshadmin":1048576}` (any integer from 0 to
  `0xFFFFFFFF` is accepted: [meshuser.js#L6296][mu-addmeshuser]). **`meshctrl
  AddUserToDeviceGroup` has no flag for this bit** ([meshctrl.js#L1696-L1717][mctl-addusertogroup]),
  so it can grant Details only with `--fullrights`. Do not use it for this step.
- **Bits that must stay off:** everything else, Full Rights above all. Full Rights also returns
  BitLocker recovery passwords in `getsysinfo` ([meshuser.js#L7033-L7041][mu-getsysinfo]).
  `LIMITEVENTS` would only drop events aimed at other users, but leave it off as well.
- **Site rights.**
  - The account needs no site rights (`siteadmin` unset or `0`).
  - It must not be a full administrator: an administrator listed in
    `settings.manageAllDeviceGroups` sees every group ([webserver.js#L10018-L10030][ws-allmesh]).
  - It must not have `SITERIGHT_ALLEVENTS` (`0x800`), which subscribes it to all events
    ([webserver.js#L5406-L5427][ws-subscribe]).
  - It must not have `SITERIGHT_NOMESHCMD` (`0x80`, "no tools"). That right *refuses* `x-meshauth`
    and `?user=` connections with `notools`
    ([webserver.js#L9565-L9571][ws-wsauth-header]), so setting it to make the account safer would
    break the add-on.
- **A token cannot be restricted further.** It carries no scopes. The only knobs are its expiry
  and the domain setting `passwordRequirements.loginTokens` (`false`, or a list of the accounts
  and user groups allowed tokens). There is no per-account or per-token address restriction:
  `userAllowedIp` is domain-wide, and control.ashx authenticates with `noAuthOk` set, a path that
  skips `checkUserIpAddress` ([webserver.js#L7661][ws-control], [#L9392-L9399][ws-wsauth]).
- **2FA.**
  - Tokens skip an existing second factor ([webserver.js#L1121-L1122][ws-2fa]).
  - When the domain sets `passwordRequirements.force2factor: true` and the account has **no**
    second factor, 1.3.2 lets control.ashx connect but answers every command outside a short
    list of account-security commands with `result: "Two-factor authentication required"`
    ([meshuser.js#L706-L720][mu-force2fa], [webserver.js#L1160-L1168][ws-force2fa]).
  - On such servers, then, the add-on's account needs a second factor set up once (for example
    TOTP), after which its token works without it. Accounts whose names start with `~` are exempt.
  - This check is new in 1.3.2: neither `force2factorPending` nor the refusal message is in
    1.3.1.

## 3. Listing groups and devices

All commands are JSON objects with an `action`. Most handlers echo `responseid` (meshctrl uses
`"meshctrl"`) or `tag` for correlation, but `lastconnect` echoes neither: correlate by `nodeid`.

- **Groups.** `{"action":"meshes"}` → `{"action":"meshes","meshes":[…]}`, holding the groups the
  user has any link to, deleted ones excluded ([meshuser.js#L7196-L7199][mu-meshes],
  [webserver.js#L10018-L10048][ws-allmesh]). A group has:
  - `_id: "mesh/<domain>/<base64 id, + as @, / as $>"` ([meshuser.js#L2274][mu-createmesh]);
  - `name`, `desc`, `domain`, `flags` (`1` = auto-remove devices that disconnect);
  - `mtype`: `1` Intel AMT only, `2` agents, `3` local (agentless) devices, `4` IP-KVM;
  - `links`: every user and user group on the group with their rights, so the add-on reads other
    accounts' names too.
- **Devices.** `{"action":"nodes"}` returns every visible device; adding `"meshid"` (full id, or
  only its last segment) narrows it to one group ([meshuser.js#L734-L905][mu-nodes]). The answer
  is `{"action":"nodes","nodes":{"<meshid>":[node,…]}}`, with `meshid` taken out of each node.
  - **Paging.** When the domain sets `maxDeviceView`, the answer is one page (`skip`, `limit`,
    `totalcount`). The session then also *drops events for devices outside that page*
    ([meshuser.js#L9033-L9041][mu-paging]), so the add-on must not run against a domain with
    paging, or must page through and accept that.
  - **Telling paging apart.** `serverinfo` carries `maxdeviceview` only when the domain sets it
    ([meshuser.js#L663][mu-serverinfo-mdv]). With `"maxDeviceView": 1` and two devices,
    `serverinfo.maxdeviceview` was `1` and `nodes` answered `skip: 0, limit: 1, totalcount: 2`
    with one device; without the setting, `serverinfo` had no such key and `nodes` no paging
    fields **(run)** (section 8.1, B). The add-on can read it from the first message it gets.
  - **Node fields** (from the record the agent creates, [meshagent.js#L926][ma-addnode], and
    updates, [meshagent.js#L1985-L2001][ma-coreinfo]):
    - `_id: "node/<domain>/<id>"`. For agents, `<id>` is the base64 of the SHA-384 of the agent
      certificate's public key, with `+` as `@` and `/` as `$`: 48 bytes, 64 characters
      ([meshagent.js#L548][ma-nodeid], [#L1256][ma-dbnodekey]). In the default domain the id
      reads `node//<id>`.
    - `name` (the name shown, which can be edited), `rname` (the device's own computer name),
      `host` (local devices).
    - `osdesc` (a string the agent reports, such as a distribution and version), `icon`.
    - `ip`: the address the agent connected from, as the server sees it, without the port
      ([meshagent.js#L2000][ma-coreinfo]).
    - `agent: {ver, id, caps, core, root}`. `agent.id` is the architecture number: `3`/`4`
      Windows, `6` Linux x86-64, `16`/`29` macOS ([agenttypes.js][agenttypes]).
    - `firstconnect`, `lastbootuptime`, and `wsc`/`lsc` (security centre).
  - **Live state** is added at read time, not stored ([meshuser.js#L812-L830][mu-nodes]): `conn`
    (bitmask: `1` agent, `2` Intel AMT CIRA, `4` AMT local, `8` AMT relay, `16` MQTT), `pwr`
    (`0` unknown, `1` on, `2`–`4` sleep, `5` hibernate, `6` soft-off, `7` present, `8` off) and
    `agct` (agent connect time, ms) ([meshcentral.js#L2843-L2849][mc-connstate]). An offline
    device has no `conn` at all.
- **Last connection.**
  - `{"action":"lastconnect","nodeid":…}` → `{nodeid, time, addr}`
    ([meshuser.js#L7135-L7150][mu-lastconnect]).
  - `{"action":"lastconnects"}` → `{"lastconnects":{nodeid:time}}`, without addresses
    ([#L7153-L7186][mu-lastconnects]).
  - The record (`lc<nodeid>`) is rewritten on **every connect and disconnect**, with
    `cause: 1|0`, and `addr` is `"ip:port"` ([meshcentral.js#L2889-L2892][mc-lc-connect],
    [#L2966-L2969][mc-lc-disconnect]). So `time` is "last change of connection", and only means
    "last seen" for an offline device.
- **Everything at once.** `{"action":"getDeviceDetails","type":"json"}` answers
  `{"action":"getDeviceDetails","data":"<JSON string>"}` (no `responseid`, double-encoded). The
  string is an array of `{node, sys, net, lastConnect}` for every visible device, with live
  `conn`/`pwr` ([meshuser.js#L5487-L5836][mu-devdetails]). This suits a full resynchronisation.
- **System info and serial numbers.** `{"action":"getsysinfo","nodeid":…}` returns the stored
  record `si<nodeid>` ([meshuser.js#L7013-L7097][mu-getsysinfo]): `{hardware: {identifiers:
  {…}, windows|linux|darwin: {…}}, hash, time, …}`, or `noinfo: true` when there is none.
  - **Only after the agent has reported.** On every agent connection the server sends the agent
    the hash it holds, and the agent sends `sysinfo` when its own hash differs
    ([meshagent.js#L1111-L1113][ma-sysinfo-ask], [meshcore.js#L2173-L2178][core-sysinfo],
    [#L2394-L2467][core-getsysinfo]). The server stores the record and raises `sysinfohash`
    ([meshagent.js#L1510-L1527][ma-sysinfo-save]). A device that has just been added, a local
    device, or an Intel-AMT-only device has no system info.
  - **What each OS reports** ([computer-identifiers.js][ci]):

    | OS | `chassis_serial` | `bios_serial` | `board_serial` | Other |
    |---|---|---|---|---|
    | Windows ([#L522-L559][ci-win]) | `Win32_SystemEnclosure.SerialNumber` | `Win32_BIOS.SerialNumber` | `Win32_BaseBoard.SerialNumber` | `product_uuid`, `chassis_assettag` |
    | Linux ([#L69-L213][ci-linux]) | not in `identifiers` | DMI `product_serial` | DMI `board_serial` | `product_uuid` (DMI `product_uuid`, readable only by root); every readable `/sys/class/dmi/id` file is also in `hardware.linux`, so DMI `chassis_serial` appears as `hardware.linux.chassis_serial` |
    | Raspberry Pi ([#L82-L87][ci-linux]), WSL ([#L78-L80][ci-linux]) | none | none | Raspberry Pi: device-tree serial; WSL: none | no `product_uuid` |
    | macOS ([#L726-L745][ci-mac]) | none | none | `IOPlatformSerialNumber` (the Mac's serial) | `product_uuid` |
    | others | the module throws "Unsupported Platform" ([#L953-L965][ci-exports]) | | | |

  - **Placeholders.** Values are trimmed, and only empty or `None` ones are dropped
    ([#L17-L24][ci-trim]). Placeholders such as "To be filled by O.E.M." or "Default string" come
    through as they are **(unconfirmed which ones occur; common in DMI)**. Since the core matches
    by serial number, the add-on should ignore known placeholders, or they will produce false link
    proposals.
  - **Suggested order:** Windows `chassis_serial` → `bios_serial`; Linux `bios_serial` →
    `hardware.linux.chassis_serial`; macOS `board_serial`.
  - On Linux, `/sys/class/dmi/id/product_serial` is readable only by root **(unconfirmed for the
    agent's packaging, though the installed agent runs as root)**.
  - **Its time and its id.** `time` is when the server stored the record, `Date.now()` as the
    agent's `sysinfo` came ([meshagent.js#L1510-L1527][ma-sysinfo-save]). The reply echoes the
    command's `tag`, not its `responseid`, and gives BitLocker data (`hardware.windows.bitlocker`,
    the volumes' `recoveryPassword`) only to an account whose rights are exactly Full Rights
    ([meshuser.js#L7013-L7097][mu-getsysinfo]).
  - **CPU, memory and volumes** ([computer-identifiers.js][ci]). `identifiers.cpu_name` is the
    CPU's model on every OS. Linux's volumes are what `df -T -x tmpfs -x devtmpfs -x efivarfs`
    lists, `{size, used, available, mount_point, type}` as strings of KiB
    ([#L204-L209][ci-linux-df]); its memory is DMI's slots, `linux.memory.Memory_Device[].Size`
    as `16 GB` or `No Module Installed`, on a Raspberry Pi its ARM and GPU shares as `948M`
    ([#L88-L98][ci-linux]). macOS's memory is `darwin.memory[].Size` from `system_profiler`, and
    its volumes come from `df -aHY`, sizes rounded in powers of 1000 as `500G`
    ([#L768-L798][ci-mac-memory], [#L839-L862][ci-mac-df]).
- **Network info.** `{"action":"getnetworkinfo","nodeid":…}` returns the stored record
  `if<nodeid>` as `{nodeid, updateTime, netif, netif2}`, where `netif2` lists each interface's
  addresses by its name (`address`, `family`, `mac`, `status`, `type`…), or `netif: null, netif2:
  null` when there is none; without Device Details it answers `noinfo: true`
  ([meshuser.js#L6988-L7009][mu-getnetinfo-whole]). **Neither the reply nor `noinfo`'s echoes the
  command's `responseid`, and the reply does not echo its `tag` either**: replies to several reads
  under way are told apart by their `nodeid`. The agent sends it as `netinfo`; the server stores
  it with `updateTime` and raises `ifchange` ([meshagent.js#L1364-L1390][ma-netinfo]).

## 4. Events

**Subscription.** At connect, the session subscribes to its user id, `server-allusers` and every
key of its `links` (group ids, device ids, user groups), plus `*` for full administrators or
`SITERIGHT_ALLEVENTS` ([webserver.js#L5406-L5427][ws-subscribe], [meshuser.js#L496][mu-subscribe]).

- Device events are dispatched to `*`, the group id and its user groups
  ([webserver.js#L10253-L10271][ws-targets]), so a linked user gets only the events of its groups
  (and devices).
- For group targets, `HandleEvent` also applies `LIMITEVENTS` ([meshuser.js#L464-L478][mu-handleevent]).
- When the user's links change (added to or removed from a group, a group deleted), the server
  sends the session `resubscribe` and the subscription is rebuilt
  ([meshuser.js#L445][mu-handleevent], [#L6361][mu-addmeshuser-resub], [#L2397][mu-deletemesh]).
- Every event reaches the client as `{"action":"event","event":{…}}`.

| `event.action` | Raised when | Payload (besides `etype`, `domain`, `msg…`) | Source |
|---|---|---|---|
| `addnode` | An agent connects for the first time, or a local or AMT device is added | `node` (whole record, without live state) | [meshagent.js#L931-L936][ma-addnode], [meshuser.js#L2793][mu-addlocal] |
| `changenode` | Name, OS description, address, agent info or similar changes | `nodeid`, `node` (whole record) | [meshagent.js#L2156][ma-changenode] |
| `removenode` | A device is deleted (`removedevices`); a temporary agent, or an agent in an auto-remove group, disconnects; or the inactive-device expiry removes it | `nodeid` | [meshuser.js#L3085][mu-removenode], [meshagent.js#L116-L130][ma-tempremove], [db.js#L178-L292][db-expire] |
| `nodemeshchange` | A device is moved to another group | `nodeid`, `node`, `oldMeshId`, `newMeshId` | [meshuser.js#L2977-L2982][mu-movenode] |
| `nodeconnect` | Connectivity or power changes | `meshid`, `nodeid`, `conn`, `pwr`, `ct` (connect time); `conn: 0` means fully offline | [meshcentral.js#L2887][mc-nodeconnect], [#L2991][mc-nodedisconnect] |
| `sysinfohash` | The agent sent new system info | `nodeid`, `hash`; call `getsysinfo` again | [meshagent.js#L1525][ma-sysinfo-save] |
| `ifchange` | The agent sent new network info | `nodeid`; call `getnetworkinfo` again | [meshagent.js#L1388][ma-netinfo] |
| `createmesh`, `meshchange`, `deletemesh` | Group created, changed, deleted | `meshid`, `name`, `mtype`, `links`… | [meshuser.js#L2320][mu-createmesh-ev], [#L2384][mu-deletemesh] |

- **Deleting a group sends no per-device `removenode`.**
  - The handler raises `deletemesh`, sends `resubscribe` to the group's users, marks the group
    deleted, and removes its devices with `db.RemoveMeshDocuments` without any event
    ([meshuser.js#L2347-L2462][mu-deletemesh]).
  - Besides the sessions, only the IP-KVM manager listens on `server-deletemesh`
    ([meshipkvm.js#L41][ipkvm-listen]).
- **Losing access looks like deletion.** When the account loses its link to a group, its devices
  simply stop being listed, as when the group is deleted. What the add-on does then is decided in
  [ADR 0011](../adr/0011-an-add-on-leaves-alone-what-it-no-longer-sees.md): a covered name it no
  longer sees is reported as a conflict and retires nothing.
- **`changenode` events from the agent** carry `node` with `CloneSafeNode` (credentials masked);
  `HandleEvent` cleans RDP/SSH entries per user ([meshuser.js#L450-L460][mu-handleevent]).
- **No replay.** Events with `nolog` (`nodeconnect` and most agent events) are not stored at all,
  and stored events are an audit log (`{"action":"events"}`), not a stream to resume from.
  After every (re)connect: `meshes`, then `nodes` (or `getDeviceDetails`), then a comparison with
  the assets supplied. Sending the whole inventory again is already safe in the core
  (`sdk/README.md`, "Supplying assets").
- **Liveness.** The server sets TCP keep-alive (240 s) on the session
  ([meshuser.js#L497][mu-subscribe]); `ping`/`pong` are accepted commands
  ([meshuser.js#L707][mu-force2fa]). `{"action":"ping"}` gets `{"action":"pong"}`, without
  `responseid` or `tag` ([meshuser.js#L7201-L7202][mu-ping]) **(run)**, so an application-level
  ping on a timer is the add-on's way to notice a half-open connection. Since the pong carries no
  correlation, keep one ping outstanding at a time.

## 5. Links into the web UI

- **Device tabs.** In the classic UI the tabs call `go(10)` General, `go(11)` Desktop, `go(12)`
  Terminal, `go(13)` Files, `go(14)` Intel AMT, `go(15)` Console, `go(16)` Events, `go(17)`
  Details, `go(18)` Software ([default.handlebars#L234-L244][ui-tabs]). The modern UI uses the
  same numbers ([default3.handlebars#L401-L405][ui3-tabs]). **11, 12 and 13 are confirmed.**
- **Opening a device.** `gotoStartViewPage()` reads `viewmode` (from the session or the query:
  [webserver.js#L3370-L3376][ws-viewmode]) and `gotonode`. It opens `'node/' + <page's domain> +
  '/' + gotonode`, and first converts a 96-character `gotonode` from hex to the base64 form
  ([default.handlebars#L4259-L4268][ui-gotonode]; same in [default3.handlebars#L5172-L5175][ui3-gotonode]
  and the mobile page). The UI builds such links itself as
  `'?gotonode=' + id.split('/')[2] + '&viewmode=' + x` ([default.handlebars#L20620][ui-newwindow]).
- **Encoding.** The page parses arguments with `parseUriArgs()` **without** decoding
  ([default.handlebars#L1768][ui-parseargs]), and `isSafeString2` drops any value containing
  `% < > & " ' + ( ) #` ([common-0.0.1.js#L116-L131][common-args]). A percent-encoded id
  (`%40`, `%24`) therefore silently does nothing. Put the base64 id in raw (`@` and `$` are legal
  in a query), or better the **hex form**: `hex(base64decode(id with @→+, $→/))`, 96 characters.
- **Domain.** The id carries its domain, but the link takes only the last segment, so the link's
  base must be the device's domain URL: `https://meshcentral.example.com/` for the default domain,
  `https://meshcentral.example.com/<domainid>/` for a domain without its own DNS name, or the
  domain's own host name ([meshcentral.js#L1615][mc-domainurl]). The add-on's configuration
  should take that base URL (the public one agents use), not derive it from the WebSocket URL.
- **Example.**
  `https://meshcentral.example.com/?gotonode=<96 hex chars>&viewmode=11`. If the domain uses a
  `loginKey`, every page needs `&key=<key>`, a shared secret in the link (see Open points).
- **The agent's own session.**
  - The link carries no credential. With a MeshCentral session cookie the page opens on the
    device.
  - Without one, the login page posts the page's query back, and after login the server redirects
    to `domain.url + query` ([webserver.js#L1745-L1751][ws-loginredirect],
    [#L10951-L10959][ws-query]). This holds for the built-in password login **(run)**. After an
    OIDC login the query is lost **(run)**, and SAML keeps it for a link straight to `auth-saml?…`,
    or for every link once `unknownUserRootRedirect` is `/auth-saml` **(run)**: see
    [9.7](#97-after-an-oidc-login).
  - If the agent's MeshCentral account cannot see the device, `gotonode` does nothing and the page
    stays on the device list ("node not loaded": [default.handlebars#L4267][ui-gotonode]).
  - Whether the desktop opens is up to that account's rights.

## 6. Testing in CI

**Image.**

- Name: `ghcr.io/ylianst/meshcentral:<tag>`. The CI workflow tags each git tag (such as `1.3.2`)
  and branch, plus `latest`, with suffixes `-slim`, `-mongodb`, `-postgresql`, `-mysql`; there
  are also `-debian` builds ([docker/README.md][docker-readme],
  [docker-alpine.yml#L107-L115][docker-wf]). Pin a version; `latest` and `master` move.
- Configuration is `config.json` at `CONFIG_FILE` (default
  `/opt/meshcentral/meshcentral-data/config.json`), copied from a template on first start.
  - Environment variables such as `HOSTNAME`, `PORT` and `ALLOW_NEW_ACCOUNTS` are applied only
    when `DYNAMIC_CONFIG=true` ([docker/entrypoint.sh#L384-L404][docker-entry]).
  - For tests, mount a prepared `config.json` and leave dynamic configuration off. The recipe
    (section 8) sets `"cert"` to the name the server container has on the network
    (`meshcentral.test`), and its domain has no `maxDeviceView` and no `loginKey` **(run)**.
  - `"WANonly": true` refuses to create a local-device group without a relay: `createmesh` with
    `meshtype: 3` answered `result: "Invalid group type"` ([meshuser.js#L2253][mu-wanonly])
    **(run)**. The recipe leaves it out, so the server runs in its default hybrid mode.
- **Certificate names.** At the first start the server generates its own root certificate
  (`meshcentral-data/root-cert-public.crt`) and an HTTPS certificate whose names are `cert`,
  `localhost` and `127.0.0.1` ([certoperations.js#L714-L737][cert-san]). A client in another
  container on the same network verified TLS against that root by the name `meshcentral.test`,
  and was refused by the container's own name, which the certificate does not carry; from the
  host, `curl --cacert` with that root verified it by `127.0.0.1` on the published port **(run)**
  (section 8.1, B). The recipe copies the root to `$DIR/root-cert.pem`: tests use that file as
  their CA file, with `https://127.0.0.1:55443/` from the host or `wss://meshcentral.test/` from
  the network, and never an insecure mode.
- The entrypoint starts `node …/meshcentral --configfile "$CONFIG_FILE" "${ARGS}"`
  ([#L418][docker-entry-run]). `ARGS` is quoted as **one** argument (section 8.1, C):
  - a single flag works, also with a value written `--flag=value`: `ARGS=--port=8443` moved the
    server to port 8443, over the `port` of `config.json` **(run)**;
  - anything with a space is one invalid argument: `ARGS="--showusers --showmeshes"` printed
    `Invalid argument "showusers --showmeshes", use --help.` and the server exited, so the
    container stopped ([meshcentral.js#L147-L174][mc-args]) **(run)**;
  - several flags can go in environment variables `MESHCENTRAL_<flag>` instead
    ([#L175-L186][mc-args]), but `config.json` settings override them ([#L190][mc-args]):
    `MESHCENTRAL_AGENTPORT=8445` opened an agent port, while `MESHCENTRAL_PORT=8444` lost to the
    `port` of `config.json` **(run)**.
  - For tests, put settings in `config.json`, and override the entrypoint for one-shot commands.
- Data lives in `/opt/meshcentral/meshcentral-data` (database, certificates). The image also
  declares volumes for `meshcentral-backups`, `meshcentral-files` and `meshcentral-web`, so every
  container leaves three anonymous volumes behind unless it is removed with them (`podman rm -v`,
  `run --rm`, `compose down -v`).
- Without a database setting the server uses the embedded NeDB in that folder
  ([db.js#L1370-L1380][db-default]), so the `-slim` image ("local only" in the README) is enough
  for tests **(run)**.
- **MeshAgent downloads.** At every start without the MeshAgent binaries and without the
  setting below, the server begins "Downloading 28 default agent files (106 MiB) from GitHub
  releases…" and, after 6 seconds, starts without them
  ([meshcentral.js#L2006-L2013][mc-agentdefaults]) **(run)**, as the spike's first starts showed
  before the setting was added. The setting `"agentDownloads": {"enabled": false}` turns the
  download off
  ([agentbuilds.js#L395][agentbuilds-settings], [#L514][agentbuilds-enabled]); the server then
  logs a warning that the 28 default agent files are missing and starts **(run)**. Routes 1 and 2
  below need no MeshAgent binaries; route 3 does.
- **Readiness.** `GET /health.ashx` answers `ok` as soon as the web server listens
  ([webserver.js#L7645][ws-health]). With certificates already in the volume the server answered
  a few seconds after its container started, and the whole recipe of section 8, with its two
  starts, took about 40 seconds **(run)**. Poll it with a short timeout per attempt (`curl
  --max-time`), rather than waiting a fixed time.

**Accounts without a browser.**

- `--createaccount <name> --pass <password> [--email …]` and `--adminaccount <name>` write to the
  database and exit ([meshcentral.js#L1121-L1145][mc-createaccount],
  [#L1184-L1197][mc-adminaccount]). `--adminaccount` (and `--createaccount` with `--hashpass`)
  prints "This command will only work if MeshCentral is stopped", because the running server
  caches users; `--createaccount` with `--pass` prints only "Done." **(run)**. Run them in
  one-shot containers (same image, same data volume, entrypoint overridden to `node
  /opt/meshcentral/meshcentral/meshcentral --configfile
  /opt/meshcentral/meshcentral-data/config.json …`, as the entrypoint passes it) before the
  server starts.
- **Order.** No first start is needed: on an empty volume, `--createaccount` creates the NeDB
  files and the account, and certificates are generated later by the first real start **(run)**.
  `--adminaccount` must come after `--createaccount` of the same account; on an account that does
  not exist it prints `Unknown userid` and changes nothing **(run)** (section 8.1, C). Each
  command takes a few seconds (a Node start and a password hash) and exits. So: create both
  accounts, make one administrator, then start the server.
- The rest goes over control.ashx:
  - as the administrator, `createmesh` (`meshtype` 2 or 3), which answers with the new `meshid`
    **(run)**;
  - as the administrator, `addmeshuser` with `userids: ["user//<name>"]` and `meshadmin: 1048576`,
    which answers `success: 1`; the add-on's `meshes` then shows its link with `rights: 1048576`
    **(run)**;
  - as the add-on's account (with its password), `createLoginToken`, which works for an account
    with no site rights **(run)**.
- A test can do all this in Rust, or with any WebSocket client run in the image itself, which has
  Node and MeshCentral's `ws` module (the recipe does that). `meshctrl.js` is in the package too,
  but its `AddUserToDeviceGroup` cannot grant Details alone (section 2).

**Getting a device: three routes.**

1. **Local (agentless) device**, which works without a MeshAgent; in the recipe.
   - `createmesh` with `meshtype: 3` (refused under `WANonly`, see above), then
     `{"action":"addlocaldevice","meshid":…,"devicename":…,"hostname":"192.0.2.20","type":6}`
     (type `4` Windows, `6` Linux, `29` macOS: the MeshAgent architecture numbers of
     [agenttypes.js][agenttypes], used here as the OS hint), which needs Manage Devices on the
     group. It creates a node with `mtype: 3`, `host`, `icon: 1` and `agent: {id: <type>, caps:
     0}`, raises `addnode` ([meshuser.js#L2760-L2797][mu-addlocal]), and answers
     `{"action":"addlocaldevice","result":"ok"}` **(run)**. A refusal answers with `action:
     "changeDeviceMesh"` and the error in `result` **(source only)**.
   - `removedevices` deletes it and raises `removenode` ([meshuser.js#L2990][mu-removedevices]).
   - Such a node has **no `osdesc` and no system info (so no serial)**: `getsysinfo` answers
     `noinfo: true`, and `lastconnect` answers `noinfo: true, result: "No data"` **(run)**. It has
     no `conn` either **(run)**: the only callers of `SetConnectivityState` are MeshAgents, Intel
     AMT and IP-KVM ports.
   - It covers: an asset appears, its links are built, removal retires it. It does not cover the
     serial-number match, nor online state.
2. **Seeded database** (`--dbimport <file.json>`), confirmed **(run)**; in the recipe.
   - `--dbimport` *replaces the whole database* with an array of records, server stopped: it
     removes every record and inserts the file's as they are
     ([meshcentral.js#L1408-L1432][mc-dbimport]). So the recipe exports the database first
     (`--dbexport`, every record, [#L1389-L1397][mc-dbexport]), appends the device's records with
     `jq`, and imports the result. Records made through the API before (accounts, group, links,
     tokens) survive.
   - `--dbmerge` does **not** work for devices: it keeps only the file's `user` and `mesh` records
     ([#L1449-L1509][mc-dbmerge], "Don't add nodes"). Given device records it printed
     `Importing 0 object(s)...` and the device never appeared **(run)** (section 8.1, C).
   - **The three records**, each with a top-level `_id` (no field name may contain a `.`):
     - the device: `{_id: "node//<id>", type: "node", domain: "", meshid: <group id>, …}`, where
       `<id>` is 64 characters of base64 with `@` for `+` and `$` for `/`
       (`openssl rand -base64 48 | tr '+/' '@$'`). The recipe adds what the add-on reads: `mtype:
       2`, `name`, `rname`, `osdesc` and `agent: {ver, id: 6, caps}` (6 = Linux x86-64);
     - its system info: `{_id: "si" + <node id>, type: "sysinfo", domain: "", hash, time,
       hardware: {identifiers: {bios_serial: <chosen serial>}}}`; other identifiers
       (`chassis_serial`, `board_serial`) go next to it the same way;
     - its last connection: `{_id: "lc" + <node id>, type: "lastconnect", domain: "", meshid,
       time: <ms>, addr: "192.0.2.10:50000", cause: 0}`.
   - **What each field is needed for.** That set works: as the add-on's account (Device Details
     only), `nodes` lists the device with those fields and no `conn` (offline), `getsysinfo`
     returns the chosen serial, `lastconnect` returns `time` and `addr`, and `lastconnects` and
     `getDeviceDetails` include it **(run)**. Fewer fields were also tried (section 8.1, D):
     - The device's `type`, `domain` and `meshid` are necessary: listing (`nodes`,
       `getDeviceDetails`, `lastconnects`) queries on all three ([db.js#L3135-L3142][db-filtered]).
       A device without `domain` was missing from those lists, yet still answered `getsysinfo`
       by id **(run)**.
     - `getsysinfo` and `lastconnect` read their record by `_id` alone
       ([meshuser.js#L7020][mu-getsysinfo], [#L7143][mu-lastconnect]): a system-info record of
       only `_id` and `hardware` was served, also inside `getDeviceDetails`, and so was a
       last-connection record of only `_id`, `time` and `addr` by `lastconnect` **(run)**.
     - The last-connection record needs `type: "lastconnect"` and `domain` to appear in
       `lastconnects` and `getDeviceDetails`, which query on both ([db.js#L3149][db-filtered]):
       without them it was left out of both **(run)**.
     - `mtype`, `agent`, `osdesc` and the names are not needed by the server; they are what makes
       the device look like a MeshAgent device to the add-on.
   - That gives a deterministic serial for the link-proposal acceptance test, and a MeshAgent
     device with an OS, but it is never online.
3. **Real Linux MeshAgent in a container.**
   - **Removal on disconnect.** When an agent in a group with `flags & 1` (Auto-Remove)
     disconnects, the server deletes the device and raises `removenode`
     ([meshagent.js#L116-L130][ma-tempremove]). Stopping the agent's container then tests
     removal.
   - **Download.** `/meshagents?id=<meshid last segment>&installflags=1&meshinstall=6` returns the
     Linux x86-64 agent with the group's settings and the Linux installer script embedded
     ([webserver.js#L6350-L6377][ws-meshinstall]). No login is needed unless `lockAgentDownload`
     is set ([webserver.js#L7006-L7058][ws-msh]). The plain binary is at `/meshagents?id=6`, and
     the settings file at `/meshsettings?id=<meshid last segment>`.
   - **Running in the foreground.** With `InstallFlags=1`, that installer runs the agent in the
     foreground on `./meshagent -connect` ([meshinstall-linux.js#L158-L190][linux-connect]). It
     passes `--AgentCapabilities="0x00000020"`, which marks a temporary agent, also deleted on
     disconnect ([#L94-L102][linux-connectargs]). Running the plain binary with a `.msh` file
     next to it is the other way **(unconfirmed: its command line belongs to the MeshAgent repo,
     not read)**.
   - **Server name.** The settings hold `MeshID`, `ServerID` (the agent certificate hash) and
     `MeshServer=wss://<server name>:<port>/agent.ashx`. The server name comes from the server's
     certificate name or `agentAliasDns`, so it must resolve from the agent's container: use the
     server container's network name as `cert`.
   - It gives `conn: 1`, `osdesc` (of the container's distribution), `ip`, and system info with
     the runner's DMI values: `bios_serial`, plus `hardware.linux.chassis_serial` if root in the
     container can read them.
   - **Since 1.3.0 the agent binaries are not in the package**: the server downloads a pinned
     release (`Ylianst/MeshAgent`, tag `legacy-1.2.6`) from GitHub into
     `meshcentral-data/agentbuilds` in the background after starting
     ([agent-defaults.json][agent-defaults], [agentbuilds.js#L388-L395][agentbuilds],
     [meshcentral.js#L2006-L2013][mc-agentdefaults]). GitHub-hosted runners can reach GitHub, but
     the test must wait until `/meshagents?id=6` serves a file.
   - Points to check in a spike:
     - whether the binary runs in a slim container;
     - whether a rootful container can read `/sys/class/dmi/id/product_serial` (rootless Podman
       maps root to an unprivileged user and probably cannot);
     - what serial an Azure-hosted runner reports.
   - A serial-match test can avoid depending on that value: read the device's serial from
     MeshCentral first, then create the matching asset on the other side.

**Recommendation.**

- **CI:** route 1 for asset, links and removal, and route 2 for the serial-number match, both with
  the `-slim` image pinned to `1.3.2`; the recipe of section 8 brings up one device of each, in a
  group of its own.
- **Optional, once proven in a spike:** route 3 as one end-to-end test of online state.
- Publish the server on `127.0.0.1:55443`, the port reserved for it among the ignored tests'
  fixed ports; routes 1 and 2 need only HTTPS.

## 7. Version notes

Checked by reading the file at each release tag ("present in tag X, absent in tag Y"), or by
`git log -S` for the introducing commit. A commit's `package.json` holds the version *before*
the next release, so a feature committed at "0.8.12" ships in about 0.8.13.

| Feature | Absent in | Present in | Introducing commit |
|---|---|---|---|
| `x-meshauth` header auth | – | 0.5.12 (oldest checked) | – |
| `x-meshauth` 2FA third field | – | 0.8.98 | – |
| Account login tokens (`createLoginToken`, `~t:` logins) | 0.7.65 | 0.8.98 | [`56ba656b`][c-token] (`package.json` 0.8.12), meshctrl support [`acdea410`][c-token-ctl] (0.8.29) |
| Token logins skip 2FA | – | 0.8.98 | – |
| `getDeviceDetails` | 0.7.65 | 0.8.98 | [`4aebddd1`][c-devdetails] (0.8.3) |
| Device Details right `0x100000` | 0.7.65 | 0.8.98 | [`b96c88f1`][c-detailsright] (0.8.85); before it `getsysinfo` had no such check |
| `lastconnect.addr` | 0.7.65 | 0.8.98 | – |
| `sysinfohash` event, hex `gotonode` | – | 0.7.65 | – |
| Server-supplied `computer-identifiers.js` | 1.1.16 | 1.1.17 | earlier, identifiers came from the module built into the agent binary (not checked) |
| `chassis_serial` (Windows) | 1.1.56 | 1.1.57 | [`d7ef488e`][c-chassis] |
| Default agents downloaded from GitHub (`agentbuilds.js`) | 1.2.6 | 1.3.0 | – |
| `force2factor` blocks sessions without a second factor | 1.3.1 | 1.3.2 | – |

The control channel commands used here (`meshes`, `nodes`, `getsysinfo`, `lastconnect`, the node
events) all predate 0.8.98. **Recommended minimum: 1.1.57** (for `chassis_serial`).
- From 1.1.17 to 1.1.56, everything works except that Windows devices report no `chassis_serial`,
  only `bios_serial`.
- Before 1.1.17 the identifiers came from the module built into the agent binary; that module was
  not checked here (`agents/modules_meshcore/computer-identifiers.js` is absent from the tree at
  tag 1.1.16).

## 8. Recipe: the test MeshCentral

The script below brings up the MeshCentral the add-on's tests run against, without a browser, the
same way every time. Ticket #138 turns it into a Compose profile `meshcentral` and a CI job. It:

- first removes the container, volume and network an earlier run of the same `PREFIX` left, so it
  can be run again after a failure;
- writes `$DIR/env.sh` (settings and helpers, also used by section 8.1), a `config.json` with no
  `maxDeviceView`, no `loginKey`, MeshAgent downloads off, and the certificate name
  `meshcentral.test`, which is also the server container's alias on its network;
- creates the accounts `admin` (site administrator) and `hd-addon` with one-shot containers,
  before the first start;
- starts the server on `127.0.0.1:$PORT`, copies its root certificate to `$DIR/root-cert.pem`, and
  waits until `health.ashx` answers over TLS verified against it;
- as `admin`, creates the MeshAgent group "Example MeshAgent devices" and the local-device group
  "Example local devices", links `hd-addon` to both with Device Details (`1048576`) only, and adds
  the local device `nas-01` (Linux, `192.0.2.20`);
- stops the server, seeds one MeshAgent device (`web-01`, Linux, serial `$SERIAL`, last connection
  from `192.0.2.10`) with `--dbexport`, `jq` and `--dbimport`, and starts it again;
- as `hd-addon`, creates a login token that never expires;
- writes the passwords, the token, the group ids and the device id to `$DIR/secrets.env` (single
  quoted, mode 600), and checks, as the token, that the domain has no paging, that both group
  links carry Device Details only, that the MeshAgent device is listed offline with its serial and
  last connection, that the local device is listed without OS or state, and that `ping` gets
  `pong`.

Every control.ashx step runs a small Node client (`ctl.js`, written by the script) in a container
of the same image on the server's network. It verifies TLS against `root-cert.pem` by the name
`meshcentral.test`, and exits non-zero when it is refused, when a reply does not come, or when the
socket closes with commands pending; every value the script captures goes through `jq -e`, so a
failed step stops it (`set -eu`) before `secrets.env` is written. Tests use `$DIR/root-cert.pem`
as their CA file; nothing in the recipe turns TLS verification off.

It needs `podman` or `docker` (`ENGINE`), `curl`, `openssl` and `jq` on the host. Run it as
`sh meshcentral-test.sh`, with `ENGINE`, `PREFIX`, `PORT`, `DIR` and `SERIAL` in the environment to
change the defaults. Remove everything with:

```sh
ENGINE=${ENGINE:-podman} PREFIX=${PREFIX:-hd-meshcentral}
DIR=${DIR:-${TMPDIR:-/tmp}/$PREFIX}
$ENGINE rm -f -v "$PREFIX"
$ENGINE volume rm "$PREFIX-data"
$ENGINE network rm "$PREFIX-net"
rm -rf "$DIR"
```

**Where it ran.** Podman 5.8.2 with a Podman machine on Windows, from Git Bash with
`MSYS_NO_PATHCONV=1`, `DIR` as a Windows path (`C:/…`), `PREFIX=spike134-mc` and `PORT=56134`,
with two stand-ins on the `PATH`: `jq` run from the image (`podman run --rm -i --entrypoint jq
<image>`), and `curl` with `--ssl-no-revoke` added, since the Windows `curl` (Schannel) refuses a
certificate whose revocation it cannot check. It passed; it was run again over its own leftovers,
and after everything was removed (no container, volume or network of the spike left) it was rerun
from that clean state and passed, in about 40 seconds. It has not yet run with Docker, Compose, or
on ubuntu-latest.

**For #138.**

- The data volume always goes with the bind of `config.json`: binding a single file into the
  volume leaves an empty `config.json` there, so every container on that volume (server and
  one-shots) mounts the file too.
- Accounts and the import need the server stopped, the groups, links, local device and token need
  it running: two starts. In Compose the one-shots become `run --rm --no-deps --entrypoint node`
  on the same service (not tried here).
- A health check inside the container can use the image's own `curl`:
  `curl -sf --cacert /opt/meshcentral/meshcentral-data/root-cert-public.crt
  https://127.0.0.1/health.ashx`.
- Remove the containers with their volumes (`rm -v`, `compose down -v`); the image declares three
  volumes besides the data volume.
- Tests on the host reach `https://127.0.0.1:55443/` (the certificate names `127.0.0.1`) with
  `$DIR/root-cert.pem` as CA file, and read their credentials and ids from `$DIR/secrets.env`.

```sh
#!/bin/sh
# Bring up the test MeshCentral: two accounts, two device groups, a seeded MeshAgent device, a
# local device and a login token. Rerunnable: it first removes what an earlier run left.
set -eu
ENGINE=${ENGINE:-podman}            # or docker
PREFIX=${PREFIX:-hd-meshcentral}    # container name; the volume and network get suffixes
PORT=${PORT:-55443}                 # published on 127.0.0.1 only
DIR=${DIR:-${TMPDIR:-/tmp}/$PREFIX} # env.sh, config.json, ctl.js, root-cert.pem, secrets.env
SERIAL=${SERIAL:-HD-TEST-SN-0001}   # serial number of the seeded MeshAgent device
mkdir -p "$DIR"
case "$DIR" in /*|?:/*) ;; *) DIR="$(pwd)/$DIR" ;; esac

# 1. Helpers, kept in $DIR/env.sh so that the commands of section 8.1 can use them too.
cat > "$DIR/env.sh" <<EOF
ENGINE='$ENGINE' PREFIX='$PREFIX' PORT='$PORT' DIR='$DIR'
EOF
cat >> "$DIR/env.sh" <<'EOF'
IMAGE=ghcr.io/ylianst/meshcentral:1.3.2-slim
DATA=/opt/meshcentral/meshcentral-data
CONF="$DATA/config.json"
# One-shot MeshCentral command on the data volume, server stopped; $DIR is at /work.
mc() {
  $ENGINE run --rm -v "$PREFIX-data:$DATA" -v "$DIR/config.json:$CONF:ro" -v "$DIR:/work:ro" \
    --entrypoint node "$IMAGE" /opt/meshcentral/meshcentral/meshcentral --configfile "$CONF" "$@"
}
# control.ashx as account $1 with password $2, from a container on the server's network, TLS
# verified against root-cert.pem by the name meshcentral.test. MC_QUERY adds a query (?key=…).
ctl() {
  $ENGINE run --rm -i --network "$PREFIX-net" -v "$DIR/ctl.js:/ctl.js:ro" \
    -v "$DIR/root-cert.pem:/ca.pem:ro" -e MC_CA=/ca.pem \
    -e MC_URL="${MC_URL:-wss://meshcentral.test/}" -e MC_QUERY="${MC_QUERY:-}" \
    -e MC_USER="$1" -e MC_PASS="$2" --entrypoint node "$IMAGE" /ctl.js
}
# Start the server; copy its root certificate out, and wait until health.ashx answers over TLS
# verified against it.
start() {
  $ENGINE run -d --name "$PREFIX" --network "$PREFIX-net" --network-alias meshcentral.test \
    -p "127.0.0.1:$PORT:443" -v "$PREFIX-data:$DATA" -v "$DIR/config.json:$CONF:ro" \
    "$IMAGE" >/dev/null
  i=0
  until $ENGINE exec "$PREFIX" cat "$DATA/root-cert-public.crt" >"$DIR/root-cert.pem" 2>/dev/null &&
    [ "$(curl -s --max-time 3 --cacert "$DIR/root-cert.pem" \
      "https://127.0.0.1:$PORT/health.ashx")" = ok ]
  do
    i=$((i + 1)); if [ "$i" -gt 120 ]; then $ENGINE logs "$PREFIX"; return 1; fi; sleep 1
  done
}
stop() { $ENGINE stop "$PREFIX" >/dev/null && $ENGINE rm -v "$PREFIX" >/dev/null; }
# Append the records made by the jq program $1 to the database, server stopped; the program sees
# $mesh, $node, $serial and $now (ms) from MESH_ID, NODE_ID and SERIAL.
seed() {
  $ENGINE run --rm -v "$PREFIX-data:$DATA" -v "$DIR/config.json:$CONF:ro" -e CONF="$CONF" \
    -e MESH_ID="$MESH_ID" -e NODE_ID="$NODE_ID" -e SERIAL="$SERIAL" -e SEED="$1" \
    --entrypoint sh "$IMAGE" -c '
      mc="node /opt/meshcentral/meshcentral/meshcentral --configfile $CONF"
      $mc --dbexport /tmp/db.json &&
      jq --arg mesh "$MESH_ID" --arg node "$NODE_ID" --arg serial "$SERIAL" \
        --argjson now "$(date +%s)000" "$SEED" /tmp/db.json > /tmp/seeded.json &&
      $mc --dbimport /tmp/seeded.json'
}
cleanup() {
  $ENGINE rm -f -v "$PREFIX" >/dev/null 2>&1 || true
  $ENGINE volume rm "$PREFIX-data" >/dev/null 2>&1 || true
  $ENGINE network rm "$PREFIX-net" >/dev/null 2>&1 || true
}
EOF
. "$DIR/env.sh"
cleanup

# 2. The configuration: no maxDeviceView, no loginKey, the network alias as certificate name.
#    (No "WANonly": it refuses local-device groups without a relay.)
cat > "$DIR/config.json" <<'EOF'
{
  "settings": {
    "cert": "meshcentral.test",
    "port": 443,
    "redirPort": 0,
    "mpsPort": 0,
    "selfUpdate": false,
    "agentDownloads": { "enabled": false }
  },
  "domains": {
    "": { "title": "Test MeshCentral", "newAccounts": false, "minify": true }
  }
}
EOF

# 3. A control.ashx client: x-meshauth login, one JSON command per stdin line, each sent after the
#    previous one's reply ({"sleep": ms} waits); prints every message received, one per line;
#    exits non-zero when refused, on a missing reply, or when the socket closes with work pending.
cat > "$DIR/ctl.js" <<'EOF'
const WebSocket = require('/opt/meshcentral/meshcentral/node_modules/ws');
const fs = require('fs');
const cmds = fs.readFileSync(0, 'utf8').split(/\r?\n/).filter(s => s.trim()).map(JSON.parse);
const b64 = s => Buffer.from(s).toString('base64');
const env = process.env;
const ws = new WebSocket(env.MC_URL + 'control.ashx' + env.MC_QUERY, {
  headers: { 'x-meshauth': b64(env.MC_USER) + ',' + b64(env.MC_PASS) },
  ca: fs.readFileSync(env.MC_CA)
});
let started = false, waiting = null, timer = null;
function next() {
  clearTimeout(timer);
  const c = cmds.shift();
  if (c === undefined) { waiting = null; ws.close(); return; }
  if (c.sleep !== undefined) { waiting = 'sleep'; timer = setTimeout(next, c.sleep); return; }
  if (c.responseid === undefined) c.responseid = 'ctl';
  waiting = (c.action === 'ping') ? 'pong' : c.action.toLowerCase();
  ws.send(JSON.stringify(c));
  timer = setTimeout(() => { console.error('no reply to ' + c.action); process.exit(1); }, 15000);
}
ws.on('message', (data) => {
  const s = data.toString(); console.log(s);
  const m = JSON.parse(s);
  if (m.action === 'close') { console.error('refused: ' + m.msg); process.exit(1); }
  if (m.action === 'userinfo' && !started) { started = true; next(); return; }
  const action = (typeof m.action === 'string') ? m.action.toLowerCase() : null;
  if (waiting !== null && action === waiting) { waiting = null; next(); }
});
ws.on('close', () => process.exit(started && waiting === null && cmds.length === 0 ? 0 : 1));
ws.on('error', (e) => { console.error(String(e)); process.exit(1); });
EOF

# 4. Volume, network, and both accounts, before the first start.
$ENGINE volume create "$PREFIX-data" >/dev/null
$ENGINE network create "$PREFIX-net" >/dev/null
ADMIN_PASS=$(openssl rand -hex 16)
ADDON_PASS=$(openssl rand -hex 16)
mc --createaccount admin --pass "$ADMIN_PASS"
mc --createaccount hd-addon --pass "$ADDON_PASS"
mc --adminaccount admin

# 5. First start. The administrator creates a MeshAgent group and a local-device group, links the
#    add-on's account to both with Device Details (0x100000) only, and adds a local device.
start
group() {   # $1 = name, $2 = type (2 MeshAgent, 3 local devices); prints the group id
  jq -nc --arg n "$1" --argjson t "$2" '{action: "createmesh", meshname: $n, meshtype: $t}' \
    | ctl admin "$ADMIN_PASS" | jq -er 'select(.action == "createmesh") | .meshid'
}
MESH_ID=$(group "Example MeshAgent devices" 2)
LOCAL_MESH_ID=$(group "Example local devices" 3)
for m in "$MESH_ID" "$LOCAL_MESH_ID"; do
  jq -nc --arg m "$m" \
    '{action: "addmeshuser", meshid: $m, userids: ["user//hd-addon"], meshadmin: 1048576}' \
    | ctl admin "$ADMIN_PASS" | jq -e 'select(.action == "addmeshuser") | .success == 1' >/dev/null
done
jq -nc --arg m "$LOCAL_MESH_ID" \
  '{action: "addlocaldevice", meshid: $m, devicename: "nas-01", hostname: "192.0.2.20", type: 6}' \
  | ctl admin "$ADMIN_PASS" | jq -e 'select(.action == "addlocaldevice").result == "ok"' >/dev/null

# 6. Seed a MeshAgent device: stop, export the database, append the device's three records, import.
stop
NODE_ID="node//$(openssl rand -base64 48 | tr '+/' '@$')"
seed '. + [
  {_id: $node, type: "node", domain: "", meshid: $mesh, mtype: 2, name: "web-01", rname: "web-01",
   osdesc: "Debian GNU/Linux 12 (bookworm)", agent: {ver: 0, id: 6, caps: 15}},
  {_id: ("si" + $node), type: "sysinfo", domain: "", hash: "seeded", time: $now,
   hardware: {identifiers: {bios_serial: $serial}}},
  {_id: ("lc" + $node), type: "lastconnect", domain: "", meshid: $mesh, time: $now,
   addr: "192.0.2.10:50000", cause: 0}
]'
start

# 7. The add-on's account creates its login token (expire 0 = never).
TOKEN=$(echo '{"action":"createLoginToken","name":"hd-addon tests","expire":0}' \
  | ctl hd-addon "$ADDON_PASS" | jq -ec 'select(.action == "createLoginToken")')
TOKEN_USER=$(echo "$TOKEN" | jq -er .tokenUser)
TOKEN_PASS=$(echo "$TOKEN" | jq -er .tokenPass)
umask 077   # single quotes: group and device ids may contain '$'
cat > "$DIR/secrets.env" <<EOF
HD_MESHCENTRAL_ADMIN_PASS='$ADMIN_PASS'
HD_MESHCENTRAL_ADDON_PASS='$ADDON_PASS'
HD_MESHCENTRAL_TOKEN_USER='$TOKEN_USER'
HD_MESHCENTRAL_TOKEN_PASS='$TOKEN_PASS'
HD_MESHCENTRAL_MESH_ID='$MESH_ID'
HD_MESHCENTRAL_LOCAL_MESH_ID='$LOCAL_MESH_ID'
HD_MESHCENTRAL_NODE_ID='$NODE_ID'
HD_MESHCENTRAL_SERIAL='$SERIAL'
EOF

# 8. Check, as the token: no paging, Device Details on both groups, the MeshAgent device offline
#    with its serial and last connection, the local device without OS or state, and pong.
jq -nc --arg n "$NODE_ID" '{action: "meshes"}, {action: "nodes"},
    {action: "getsysinfo", nodeid: $n}, {action: "lastconnect", nodeid: $n}, {action: "ping"}' \
  | ctl "$TOKEN_USER" "$TOKEN_PASS" > "$DIR/check.jsonl"
jq -se --arg n "$NODE_ID" --arg s "$SERIAL" --arg m "$MESH_ID" --arg l "$LOCAL_MESH_ID" '
  def reply(a): map(select(.action == a))[0];
  def one(f): map(select(f)) | length == 1;
  (reply("serverinfo").serverinfo | has("maxdeviceview") | not)
  and (reply("meshes").meshes | map(.links["user//hd-addon"].rights) == [1048576, 1048576])
  and (reply("nodes").nodes[$m] | one(._id == $n and .mtype == 2 and (has("conn") | not)))
  and (reply("nodes").nodes[$l]
    | one(.name == "nas-01" and .mtype == 3 and (has("osdesc") or has("conn") | not)))
  and (reply("getsysinfo").hardware.identifiers.bios_serial == $s)
  and (reply("lastconnect").addr == "192.0.2.10:50000")
  and (reply("pong") != null)' < "$DIR/check.jsonl" >/dev/null
echo "Ready on https://127.0.0.1:$PORT/ (CA $DIR/root-cert.pem, secrets $DIR/secrets.env)"
```

### 8.1 Commands behind the other findings

These commands, run after the recipe in the same environment, reproduce the **(run)** claims the
recipe does not check: token sessions (A), the certificate's names and the domain settings
`maxDeviceView` and `loginKey` (B), the account order, `--dbmerge`, `ARGS` and `MESHCENTRAL_*`
variables (C), and which device fields the server needs (D). The comments say what each printed
in the spike. They leave the server changed (extra tokens, devices `web-02` and `web-03`, two
failed logins of the token accounts); run the recipe again for a clean one.

```sh
DIR=${DIR:-${TMPDIR:-/tmp}/${PREFIX:-hd-meshcentral}}
. "$DIR/env.sh"; . "$DIR/secrets.env"
ADDON_PASS=$HD_MESHCENTRAL_ADDON_PASS
TOKEN_USER=$HD_MESHCENTRAL_TOKEN_USER TOKEN_PASS=$HD_MESHCENTRAL_TOKEN_PASS
echo "=== A"
# A. Tokens, server running. Two new tokens of hd-addon: one never expires, one after a minute.
new_token() {
  jq -nc --argjson e "$1" '{action: "createLoginToken", name: "trial", expire: $e}' \
    | ctl hd-addon "$ADDON_PASS" \
    | jq -er 'select(.action == "createLoginToken") | .tokenUser + " " + .tokenPass'
}
set -- $(new_token 0) $(new_token 1)
# A session on each stays open 80 s; the first also creates a token of its own.
printf '%s\n' '{"action":"createLoginToken","name":"by a token","expire":5}' '{"sleep":80000}' \
  '{"action":"nodes"}' | ctl "$1" "$2" > "$DIR/revoked.jsonl" &
printf '%s\n' '{"sleep":80000}' '{"action":"nodes"}' | ctl "$3" "$4" > "$DIR/expired.jsonl" &
sleep 10
jq -nc --arg t "$1" '{action: "loginTokens", remove: [$t]}' | ctl hd-addon "$ADDON_PASS" >/dev/null
echo '{"action":"ping"}' | ctl "$1" "$2"   # refused: noauth-2d (revoked)
wait
echo '{"action":"ping"}' | ctl "$3" "$4"   # refused: noauth-2d (expired)
grep -c '"action":"nodes"' "$DIR/revoked.jsonl" "$DIR/expired.jsonl"   # 1 each: both answered
grep -c '"action":"createLoginToken"' "$DIR/revoked.jsonl"             # 1: made by a token

echo "=== B"
# B. The certificate's names, and the domain settings maxDeviceView and loginKey.
echo '{"action":"ping"}' | MC_URL="wss://$PREFIX/" ctl "$TOKEN_USER" "$TOKEN_PASS"
#   ERR_TLS_CERT_ALTNAME_INVALID: the container's name is not in the certificate
cp "$DIR/config.json" "$DIR/config.orig.json"
stop
jq '.domains[""].maxDeviceView = 1' < "$DIR/config.orig.json" > "$DIR/config.json"
start
echo '{"action":"nodes"}' | ctl "$TOKEN_USER" "$TOKEN_PASS" | jq -c '
  if .action == "serverinfo" then .serverinfo.maxdeviceview
  elif .action == "nodes" then {skip, limit, totalcount, listed: ([.nodes[][]] | length)}
  else empty end'
#   1, then {"skip":0,"limit":1,"totalcount":2,"listed":1}
KEY=$(openssl rand -hex 8)
stop
jq --arg k "$KEY" '.domains[""].loginKey = $k' < "$DIR/config.orig.json" > "$DIR/config.json"
start
echo '{"action":"ping"}' | ctl "$TOKEN_USER" "$TOKEN_PASS"
#   {"action":"close","cause":"noauth","msg":"nokey"}
info_keys() { jq -c 'select(.action == "serverinfo") | .serverinfo | keys'; }
echo '{"action":"ping"}' | MC_QUERY="?key=$KEY" ctl "$TOKEN_USER" "$TOKEN_PASS" \
  | info_keys > "$DIR/keys-loginkey.json"
info_keys < "$DIR/check.jsonl" | cmp - "$DIR/keys-loginkey.json" && echo "same serverinfo keys"
for q in "" "?key=$KEY"; do
  curl -s -o "$DIR/page" -w '%{http_code}\n' --cacert "$DIR/root-cert.pem" \
    "https://127.0.0.1:$PORT/$q"
done                                                                 # 404, then 200
curl -s --cacert "$DIR/root-cert.pem" "https://127.0.0.1:$PORT/health.ashx"; echo   # ok
stop
cp "$DIR/config.orig.json" "$DIR/config.json"

echo "=== C"
# C. Server stopped: account order, --dbmerge, ARGS and MESHCENTRAL_* variables.
mc --adminaccount nobody   # Unknown userid, usage: --adminaccount [userid] --domain (domain).
jq -nc --arg m "$HD_MESHCENTRAL_MESH_ID" --arg n "node//$(openssl rand -base64 48 | tr '+/' '@$')" \
  '[{_id: $n, type: "node", domain: "", meshid: $m, name: "web-04"}]' > "$DIR/merge.json"
mc --dbmerge /work/merge.json   # Loaded 2 users and 2 meshes. / Importing 0 object(s)...
$ENGINE run --rm -v "$PREFIX-data:$DATA" -v "$DIR/config.json:$CONF:ro" \
  -e ARGS="--showusers --showmeshes" "$IMAGE" | tail -n 1
#   Invalid argument "showusers --showmeshes", use --help.   (and the container exits)
trial() {   # a server with extra options on the same data: where it listens, then removed
  $ENGINE run -d --name "$PREFIX-trial" -v "$PREFIX-data:$DATA" \
    -v "$DIR/config.json:$CONF:ro" "$@" "$IMAGE" >/dev/null
  until $ENGINE logs "$PREFIX-trial" 2>&1 | grep -q 'HTTPS server running on'; do sleep 1; done
  $ENGINE logs "$PREFIX-trial" 2>&1 | grep 'running on'
  $ENGINE rm -f -v "$PREFIX-trial" >/dev/null
}
trial -e ARGS=--port=8443                                     # ...running on meshcentral.test:8443.
trial -e MESHCENTRAL_PORT=8444 -e MESHCENTRAL_AGENTPORT=8445  # ...:443, agent-only on ...:8445.

echo "=== D"
# D. Which device fields the server needs: web-02 with bare system-info and last-connection
#    records, web-03 without domain on its device record.
MESH_ID=$HD_MESHCENTRAL_MESH_ID SERIAL=HD-TEST-SN-0002
NODE_ID="node//$(openssl rand -base64 48 | tr '+/' '@$')"; WEB02=$NODE_ID
seed '. + [{_id: $node, type: "node", domain: "", meshid: $mesh, name: "web-02"},
  {_id: ("si" + $node), hardware: {identifiers: {bios_serial: $serial}}},
  {_id: ("lc" + $node), time: $now, addr: "192.0.2.11:50000"}]'
NODE_ID="node//$(openssl rand -base64 48 | tr '+/' '@$')"; WEB03=$NODE_ID
seed '. + [{_id: $node, type: "node", meshid: $mesh, name: "web-03"},
  {_id: ("si" + $node), type: "sysinfo", domain: "",
   hardware: {identifiers: {bios_serial: $serial}}}]'
start
NAS=$(echo '{"action":"nodes"}' | ctl "$TOKEN_USER" "$TOKEN_PASS" \
  | jq -er 'select(.action == "nodes") | .nodes[][] | select(.name == "nas-01") | ._id')
jq -nc --arg a "$WEB02" --arg b "$WEB03" --arg c "$NAS" '{action: "nodes"},
    {action: "lastconnects"}, {action: "getDeviceDetails", type: "json"},
    {action: "getsysinfo", nodeid: $a}, {action: "lastconnect", nodeid: $a},
    {action: "getsysinfo", nodeid: $b}, {action: "getsysinfo", nodeid: $c},
    {action: "lastconnect", nodeid: $c}' \
  | ctl "$TOKEN_USER" "$TOKEN_PASS" | jq -c '
  if .action == "nodes" then {nodes: [.nodes[][] | .name]}
  elif .action == "lastconnects" then {lastconnects: (.lastconnects | length)}
  elif .action == "getDeviceDetails" then {getDeviceDetails: (.data | fromjson | map({
    name: .node.name, serial: .sys.hardware.identifiers.bios_serial, addr: .lastConnect.addr}))}
  elif .action == "getsysinfo" then {getsysinfo: (.hardware.identifiers.bios_serial // .result)}
  elif .action == "lastconnect" then {lastconnect: (.addr // .result)} else empty end'
#   {"nodes":["nas-01","web-01","web-02"]}: web-03, without domain, is not listed
#   {"lastconnects":1}: web-02's record, without type and domain, is left out
#   {"getDeviceDetails":[nas-01 with neither, web-01 with serial and addr, web-02 serial only]}
#   {"getsysinfo":"HD-TEST-SN-0002"} {"lastconnect":"192.0.2.11:50000"}: web-02, read by id
#   {"getsysinfo":"HD-TEST-SN-0002"}: web-03 too is answered by id
#   {"getsysinfo":"Invalid device id"} {"lastconnect":"No data"}: the local device has neither
```

## 9. Single sign-on into one device

How the help desk could give an agent short-lived access to one device's Desktop, Terminal or
Files, one click at a time, instead of relying on the agent's own MeshCentral session (section 5).
This section reads tag `1.3.2` (commit [`01f2d97`][sso-tag], the code of the image the spike ran),
and its links point at that commit, so their line numbers can differ from the `f606944` links
above. Nothing here was run: every claim is **(source only)**, and claims about browsers or
identity providers rather than MeshCentral are marked **unconfirmed**.

### 9.1 In brief

- **The `login=` cookie.** `https://<server>/?login=<cookie>&gotonode=<id>&viewmode=11` opens a
  normal, full web session as the account the cookie names, without the login page and without a
  second factor. Whoever holds the server's `LoginCookieEncryptionKey` can mint such a cookie for
  any account, administrators included. The minter sets its lifetime (`expire`, in minutes, where
  `0` means it never expires) and can make it single use (`once`). Without those fields it is valid
  for 60 minutes, any number of times. The session it opens has no lifetime of its own.
- **Device share links.** `createDeviceShareLink` makes a bearer link (`/sharing?c=…`) to one
  device. The link is limited to the chosen views (Terminal, Desktop, Files), can be view-only,
  and has a start and an end. It is anonymous (the guest name is only a label). Its creator needs
  Remote Control and Sharing on the device, and the session runs as the creator and is logged
  under the creator's name.
- **Login tokens** (`~t:`) can be made only by the session of the account they belong to, so the
  add-on cannot make one for an agent.
- **After an OIDC login, `gotonode` and `viewmode` are lost** **(run)**, `unknownUserRootRedirect`
  or not. SAML keeps them for a link that goes straight to `auth-saml?…`, and for every link once
  `unknownUserRootRedirect` is `/auth-saml` **(run)**. A share link needs no sign-in at all.
- **An OIDC account** is `user/<domain id>/~oidc:<sub>` (in the default domain
  `user//~oidc:<sub>`), unless the configuration names another claim.
- **Nothing limits a normal session** to one device or one view. Only a share link, or the rights
  of the account itself, do.

### 9.2 The `login=` URL argument

All **(source only)**.

**How the cookie is made.**

- The server keeps one key, `LoginCookieEncryptionKey`: 80 random bytes, made at the first start
  and stored in the database, or taken from `settings.loginCookieEncryptionKey` (160 hex
  characters) in `config.json`. It is read once, when the server starts
  ([meshcentral.js#L2212-L2228][sso-mc-key], [#L4055-L4058][sso-mc-genkey]).
- `encodeCookie(object, key)` adds `time` (in seconds) and encrypts the JSON with AES-256-GCM,
  using the first 32 bytes of the key and a random 12-byte IV. The result is base64 with `@` for
  `+` and `$` for `/` ([meshcentral.js#L4061-L4071][sso-mc-encode]). The same key also encrypts the
  page's own `?auth=` cookies for control.ashx and the relays
  ([webserver.js#L3392-L3393][sso-ws-authcookie]).
- A login cookie is `{u: "user/<domain>/<name>", a: 3}`.
  - `--logintoken <userid>` prints one, and `--logintokenkey` prints the key
    ([meshcentral.js#L1110-L1111][sso-mc-cli], [#L3958-L3996][sso-mc-getlt]).
  - With `--logintokengen` added, both commands make a new key and store it, which is how the key
    is rotated. Since a running server keeps the key it read at start, the rotation takes effect
    only after a restart.
  - The control.ashx command `{"action":"logincookie"}` returns such a cookie, but only for the
    session's **own** account, and only when `settings.allowLoginToken` is `true`
    ([meshuser.js#L7189-L7194][sso-mu-logincookie]).

**How the server checks it.** `handleRootRequestEx` handles it
([webserver.js#L3241-L3254][sso-ws-login]):

- **Lifetime.** It decodes `login` with a 60-minute timeout. When the cookie carries its own
  `expire` (in minutes), `decodeCookie` uses that instead, and `expire: 0` skips the time check
  altogether. A cookie dated more than 30 seconds in the future is refused
  ([meshcentral.js#L4119-L4129][sso-mc-decode]).
- **Who.** It accepts the cookie when `a == 3` and the account belongs to the page's domain, and
  sets `req.session.userid` to that account, which replaces any session the browser already had.
- **Replay.** The cookie can be used again unless it carries a `once` string
  ([meshcentral.js#L4082-L4105][sso-mc-once]).
  - With `once`, `decodeCookie` keeps that string in RAM until the cookie's lifetime plus 3
    minutes, and refuses the cookie a second time.
  - The table is neither stored nor shared with peer servers (the code marks both `TODO`). After a
    restart, or on another server of a multi-server setup, the cookie works again within its
    lifetime.
  - Cookies from `--logintoken` and from `logincookie` carry neither `expire` nor `once`: they are
    valid for 60 minutes and can be used any number of times.
- **IP binding.** The cookie is not bound to an address: its IP check is commented out (line
  3243). The *session* it opens is bound to the address that asked (`req.session.ip`). Every
  request checks that address against `cookieIpCheck`, by default `lax` (the same /24, or both
  addresses private) ([webserver.js#L7497][sso-ws-sessionip], [#L11304-L11309][sso-ws-cookieip]).
- **No second factor, no login event.** This path checks no second factor. It does not write the
  auth log or raise the `login` event that a password login raises
  ([webserver.js#L1688-L1702][sso-ws-loginevent]).
  - A locked account (site right `0x20`) is still refused when the page renders
    ([#L3357-L3369][sso-ws-locked]).
  - The account must already exist: the cookie creates none.
  - The audit trail is what the session then does, for example the `relaylog` event "Started
    desktop session", which carries the account's id ([meshrelay.js#L590-L604][sso-mr-relaylog]).
- **`allowLoginToken`: the guide and the source differ.**
  - The schema describes `allowLoginToken` as allowing login tokens in the URL in place of a user
    login ([meshcentral-config-schema.json#L448-L452][sso-schema-alt]). The MeshCentral guide
    ("Embedding MeshCentral", "Login Token") says to set it together with `allowFraming` to use
    login tokens in a frame, and gives a token one hour ([docs: Embedding MeshCentral][sso-doc-embed]).
  - In the 1.3.2 source, `allowLoginToken` gates only the `logincookie` command, which is the
    only place the code reads it. The `login=` branch requires only that the key exists, and it always
    exists once the server has started.
  - A run should settle this.
- **Other conditions.** A domain with `loginKey` also needs `&key=`
  ([webserver.js#L3142][sso-ws-root]). On a domain with `unknownUserRootRedirect`, a browser without
  a session is redirected before the cookie is read ([#L3158-L3162][sso-ws-unknownredirect]).

**What it opens.**

- **A full session** of that account: the whole UI, with every device and right the account has.
  `gotonode` and `viewmode` in the same URL work as in section 5, since the page reads them from
  its own URL ([default.handlebars#L4259-L4310][sso-ui-start]).
- **The session cookie** `xid` is the same as after a password login
  ([webserver.js#L7280-L7294][sso-ws-session]):
  - signed with `sessionKey`, `httpOnly`, with `SameSite` from `sessionSameSite` (default `lax`);
  - without `maxAge` unless `sessionTime` is set, so it lasts as long as the browser session;
  - refreshed by the open page at 80 % of `sessionTime` (default 60 minutes)
    ([default.handlebars#L1961][sso-ui-refresh], [#L1989-L1998][sso-ui-refresh2]).
- **Idle limit.** Only `userSessionIdleTimeout` sets one, and the page enforces it, not the server
  ([meshuser.js#L634-L640][sso-mu-idle], [default.handlebars#L2569-L2572][sso-ui-idle]).
- **No expiry.** A web-form login with a login token carries the token's expiry (section 1); a
  session from `login=` has no expiry of its own. The cookie is short-lived, but the session it
  opens is not.
- **The cookie stays in the address bar.**
  - From the arguments it keeps, the page drops `user`, `pass`, `gotonode`, `viewmode` and a few
    others, but not `login` ([default.handlebars#L1748-L1762][sso-ui-urlargs]; the modern UI
    the same, [default3.handlebars#L2476-L2487][sso-ui3-urlargs]).
  - When the view changes, it rewrites the URL with every argument it kept
    ([#L8493-L8498][sso-ui-replace], [default3.handlebars#L9634-L9639][sso-ui3-replace]), unless the domain sets `urlSwitching: false`
    ([webserver.js#L3599][sso-ws-urlswitch]).
  - Until the cookie expires (or has been used, with `once`), the history or a copied URL logs in
    again.

**What the key allows.** Whoever holds `LoginCookieEncryptionKey` is every account of every
domain, full administrators included.

- A `{u, a: 3}` cookie works in `login=` and in control.ashx's `?auth=`, and so does a
  `{userid, domainid}` cookie in `?auth=` ([webserver.js#L9529-L9555][sso-ws-wsauth-cookie]).
- `meshctrl --loginkey`/`--loginkeyfile` builds the second form for `--loginuser` (by default
  `admin`) and `--logindomain` ([meshctrl.js#L1398-L1425][sso-mctl-key],
  [#L2997-L3005][sso-mctl-encode]). A `--loginkey` value that is not 160 hex characters is passed
  on as a ready-made cookie.
- The same key encrypts the relay cookies and the guest cookies of share links (9.5), so its
  holder can forge those as well.

### 9.3 Login tokens

All **(source only)**. Section 1 has the details. What matters for single sign-on:

- **Only the owner can make one.** `createLoginToken` stores the token for the account of the
  session that asks ([meshuser.js#L5439-L5484][sso-mu-createtoken]). The add-on, logged in as
  itself, can make tokens only for itself.
- **Lifetime.** Set by `expire` (in minutes) at creation and stored as an absolute time; `0` means
  no expiry.
- **A browser session, two ways.** Both skip 2FA, and both have all of the account's rights.
  - The login form, with `~t:…` as the user name, records `session.loginToken` and
    `session.expire` ([webserver.js#L1728-L1732][sso-ws-formtoken]). The root page then clears the
    session once it has expired ([#L3148-L3149][sso-ws-expire]) or its token has been revoked
    ([#L3197-L3203][sso-ws-tokencheck]).
  - `?user=~t:…&pass=…` in the root URL logs in through the same `obj.authenticate`
    ([#L3176-L3196][sso-ws-urlpass]), but records neither, so that session outlives the token. It
    also puts the secret into logs and browser history.

### 9.4 Popups, frames and page arguments

All **(source only)**, except where marked.

- **Framing.** By default, every response carries `X-Frame-Options: sameorigin`
  ([webserver.js#L7440-L7487][sso-ws-headers]).
  - `settings.allowFraming: true` (or a string) drops that header.
  - `allowedFramingOrigins`, in `settings` or per domain, adds a CSP
    `frame-ancestors 'self' <origins>` instead (schema [#L461-L476][sso-schema-frame],
    [#L3158-L3168][sso-schema-frame-domain]).
  - Either setting turns on feature bit 32 ([webserver.js#L3643][sso-ws-feat32]). Without that
    bit, the page breaks out of a foreign top frame ([default.handlebars#L1740-L1746][sso-ui-framebust],
    [default3.handlebars#L2466-L2470][sso-ui3-framebust]).
- **The session cookie in a frame.** The `xid` cookie is `SameSite=Lax` by default
  (`sessionSameSite`). Browsers do not send a Lax cookie to a cross-site frame, so a page framed by
  another site would probably also need `sessionSameSite: "none"` **(unconfirmed: browser
  behaviour, not MeshCentral's)**. A popup or a new tab is a top-level page and needs none of
  these settings.
- **`allowedOrigin`** checks the `Origin` of WebSocket upgrades
  ([webserver.js#L6849-L6857][sso-ws-origin]). The page's own sockets carry MeshCentral's own
  origin, so it plays no part for a popup or a frame.
- **`hide=`** is a bitmask: 1 header, 2 tab, 4 footer, 8 title, 16 left bar, 32 back buttons. The
  domain's own `hide` is ORed in ([default.handlebars#L1789-L1796][sso-ui-hide],
  schema [#L1599-L1603][sso-schema-hide]). It changes only what is shown.
- **`node=<id>`** opens the "single device" mode
  ([webserver.js#L3381-L3383][sso-ws-node]): the page asks only for that device
  ([default.handlebars#L2361][sso-ui-nodes]) and hides the back buttons
  ([#L2184][sso-ui-back]); the modern UI asks the same way
  ([default3.handlebars#L3238][sso-ui3-nodes]). This too changes only what is shown: the session is
  still the account's full session.
- **`showPasswordLogin: false`** hides the user name and password fields of the login page
  (`passlogin`, [webserver.js#L3782][sso-ws-passlogin]). Nothing else in `webserver.js` reads it.
- **`loginKey`** is covered in section 1; it would put the key into every link.

### 9.5 Device share links

All **(source only)**.

**Creating one.**

- The command is `{"action":"createDeviceShareLink","nodeid":…,"guestname":…,"p":…,"consent":…}`
  with either `"expire": <minutes>` or `"start"`/`"end"` in UTC seconds, and optionally
  `"viewOnly": true` and `"recurring": 1|2` (daily, weekly)
  ([meshuser.js#L4687-L4845][sso-mu-share]).
- `p` is a sum: 1 Terminal, 2 Desktop, 4 Files (8 and 16 are HTTP and HTTPS web relays)
  ([#L4700][sso-mu-share-p]). `expire: 0` makes a share without an end.
- In meshctrl it is `DeviceSharing --id <node> --add <guest> --type desktop,terminal,files
  [--viewonly] [--consent notify|prompt|none] [--start …] [--end …|--duration <minutes>]`
  ([meshctrl.js#L1921-L2012][sso-mctl-share]).
- The answer carries `url` (`https://<server>:<port>/[<domain>/]sharing?c=<cookie>`) and
  `publicid`.
- The domain setting `guestDeviceSharing: false` turns the feature off, and
  `guestDeviceSharing.maxSessionTime` caps the length of a share
  ([#L4717-L4722][sso-mu-share-max], schema [#L1623-L1635][sso-schema-share]).

**Rights.** The creating account needs, on the device:

- Remote Control (`0x8`) and Sharing (`0x80000`), without the limited-input restriction;
- none of the "no terminal", "no desktop" or "no files" restrictions for the views it shares
  ([#L4732-L4758][sso-mu-share-rights]).

View-only remote control forces the share to be view-only ([#L4759-L4760][sso-mu-share-vo]). These
rights are far more than the Device-Details-only account of section 2.

**The link and what it allows.**

- **Format.** The link is only a pointer, `{a: 6, pid, e}`, encrypted with a second key,
  `InvitationLinkEncryptionKey` ([#L4783-L4787][sso-mu-share-cookie],
  [meshcentral.js#L2230-L2237][sso-mc-invkey]). The share itself is a database record
  `deviceshare-<publicid>` holding the device, the views, the consent, view-only, the times and
  the creator's user id ([meshuser.js#L4802-L4807][sso-mu-share-entry]).
- **Opening it.** The server checks the end, the start and that the record still exists, then
  serves the standalone guest viewer for that one device
  ([webserver.js#L4568-L4697][sso-ws-sharing]).
- **Anonymous and reusable.** Anyone with the link can use it, any number of times, until the end.
  `guestname` is a free-text label, and the link is bound to no account. The guest viewer's own
  cookie is bound to the address range that opened it (`ip`, [#L4681][sso-ws-share-ip]), but the
  link is not.
- **What the relay enforces.** It accepts only the shared device (`nid`) and the shared protocols
  (`usages`), passes view-only on to the agent, and checks the creator's rights again on every
  connection ([meshrelay.js#L1026-L1058][sso-mr-guest]).
- **The end of a share.** The relay closes a running session at the share's end, and also when
  the share is removed ([meshrelay.js#L161-L181][sso-mr-start], [#L763-L776][sso-mr-expire]).
  The link's lifetime is therefore also the longest a session can last.
- **Desktop multiplexing.** The two points above read `meshrelay.js`. When `desktopMultiplex` is
  set, desktop sessions go through `meshdesktopmultiplex.js` instead
  ([webserver.js#L7691-L7697][sso-ws-multiplex]). That file has its own expiry timer and closes
  on `removedDeviceShare` ([meshdesktopmultiplex.js#L1052][sso-mdm-remove],
  [#L1384-L1398][sso-mdm-expire]), but it was not compared line by line.
- **Consent.** The `consent` flags (notify, prompt, privacy bar) can make the user at the device
  accept the session first ([meshctrl.js#L1944-L1966][sso-mctl-consent]). They are not the only
  ones: at each connection `sendAgentMessage` ORs the share's flags with the device group's
  (`mesh.consent`) and the domain's (`userconsentflags`)
  ([meshrelay.js#L264-L265][sso-mr-consent], [#L286-L287][sso-mr-consent-2]; for a multiplexed
  desktop [meshdesktopmultiplex.js#L1138-L1139][sso-mdm-consent]). A share made with `consent: 0`
  gets whatever the group asks of MeshCentral's own users. The bits are 1, 2 and 4 to notify of a
  desktop, terminal or files session, 8, 16 and 32 to prompt for one, and 64 for the privacy bar.
- **The end of a guest's session does not name its share.** The relay logs it (*Ended desktop
  session* and the like, `relaylog` with `guestname`, the device and the protocol), but without
  the share's `publicid` ([meshrelay.js#L796-L818][sso-mr-ended]); the multiplexed desktop's
  *Left the desktop multiplex session* carries neither
  ([meshdesktopmultiplex.js#L295][sso-mdm-left]). The guest viewer also has *Connect* and
  *Disconnect* for each view ([sharing.handlebars#L62-L64][sso-share-desktop],
  [#L121-L122][sso-share-terminal]), so the same link opens sessions again until the share's end.
  The help desk's remote session therefore ends at the link's end, and the add-on removes the
  share after it (`addons/meshcentral/README.md`, *Remote access*).
- **Expired shares are kept.** Expiry closes the share's sessions and refuses its link, as above,
  but its record stays in the database. It goes only when shares of its device or group are next
  listed, created or removed: `deviceMeshShares` ([meshuser.js#L4512-L4515][sso-mu-purge-mesh]),
  `deviceShares` ([#L4588-L4589][sso-mu-purge-list]), `removeDeviceShare`
  ([#L4651][sso-mu-purge-remove]) and `createDeviceShareLink` ([#L4834][sso-mu-purge-create]).
- **Audit.**
  - The share raises `addedDeviceShare` and `removedDeviceShare` events under the creator's name
    ([meshuser.js#L4808-L4824][sso-mu-share-event]).
  - Sessions are logged as `relaylog` events with the creator's user id plus `guestname`
    ([meshrelay.js#L590-L604][sso-mr-relaylog]).
  - MeshCentral knows who used a link only from its guest name.
- **Listing and removing.** `deviceShares` lists the shares, and `removeDeviceShare` (`nodeid`,
  `publicid`) removes one; both need the same rights ([meshuser.js#L4551-L4685][sso-mu-share-rm]).

### 9.6 Limiting a session to one device or one view

All **(source only)**.

- **A share link** is the only thing that limits a session to one device and the chosen views
  (9.5).
- **An account's reach** comes from its links:
  - rights per device group, with the restriction bits (no desktop, no terminal, no files, view
    only: section 2);
  - or a link to a single device (`adddeviceuser`, [meshuser.js#L6130][sso-mu-adddeviceuser]).

  A session opened with `login=` has all of its account's reach.
- **`node=`, `hide=`, `gotonode` and `viewmode`** only choose what the page shows.

### 9.7 After an OIDC login

Read again for #393 (2026-12-09), on whether a link to a device can survive MeshCentral's sign-in
through an identity provider, and run against the development Keycloak (below). The sources:

- MeshCentral tag `1.3.2` ([`01f2d97`][sso-tag]), the version `compose.yaml` pins, which is still
  the latest release. Its `master` at `968eb83` (8 December 2026) has the same
  `handleStrategyLogin`, OIDC and SAML routes, `getQueryPortion` and share page, line for line.
- **openid-client 5.7.1**, which MeshCentral 1.3.2 installs for an OIDC strategy
  ([meshcentral.js#L4567][sso-mc-oidcmodule]): `lib/passport_strategy.js` and `lib/client.js`.
- **passport-saml 3.2.4**, which it installs for SAML ([meshcentral.js#L4568][sso-mc-samlmodule]):
  `src/passport-saml/strategy.ts`.
- MeshCentral's guide, *OpenID Connect Strategy* ([docs: OIDC][sso-doc-oidc], MeshCentralDocs at
  `ba1376d`), which says where MeshCentral sends the browser after a sign-out
  (`post_logout_redirect_uri`) but nothing of where it lands after a sign-in.
- Upstream, no issue or pull request asks to keep a link's target through an OIDC sign-in. The
  nearest is [#2407][sso-issue-2407] (2021, Azure AD), where MeshCentral's author answered that he
  did not know how to have the identity provider keep the arguments; it was closed in 2022 without
  a change for OIDC. SAML has carried them as `RelayState` since 1.2.6 at least, and
  [#8275][sso-pr-8275] (merged 2 November 2026, in 1.3.2) limited where it may lead to the server's
  own root URL; nothing of the kind exists for OIDC.

What MeshCentral does:

- **The login page's buttons** are static links, `auth-oidc` and `auth-saml`, without the page's
  query ([login2.handlebars#L110-L115][sso-login2], [login.handlebars#L87-L92][sso-login1]).
- **`auth-oidc`** passes the request to passport with fixed options, and MeshCentral's route does
  nothing with its query ([webserver.js#L7864-L7907][sso-ws-oidc]).
- **What openid-client does with that query: it ignores it.**
  - The strategy keeps only the parameters of an authorization response from the request's query
    (`code`, `state`, `iss`, `error` and the like: [client.js#L44-L60][oc-pickcb],
    [#L377-L378][oc-callbackparams]). With none of them, it starts a new authorization request
    ([passport_strategy.js#L84-L94][oc-start]). So `auth-oidc?gotonode=…&viewmode=…` signs in as
    `auth-oidc` alone does **(run)**.
  - Under the session key MeshCentral gives it, `oidc-<domain id>` ([webserver.js#L8813][sso-ws-oidc-sessionkey]),
    it stores `nonce`, `state`, `max_age`, `response_type` and the PKCE verifier, nothing else
    ([passport_strategy.js#L95-L123][oc-session]). The `state` is a random value it makes, unless the
    options give one, which MeshCentral's OIDC route does not (its Azure route does, with a cookie
    of its own).
  - The options MeshCentral passes (`failureRedirect`, `failureFlash`) are spread into the
    authorization request too, as `&failureRedirect=%2F&failureFlash=true` in the identity
    provider's URL **(run)**: harmless, and fixed.
- **The redirect.** The callback runs `handleStrategyLogin`, which answers with a meta refresh to
  `domain.url` plus the query of the request it handles ([webserver.js#L3125-L3135][sso-ws-strategy-redirect]):
  for OIDC the callback's own (`state`, `session_state`, `iss`, `code`). So `gotonode` and
  `viewmode` are lost, and the page opens on the device list **(run)**.
- **Nothing else carries the target.** MeshCentral stores no return target. The root page reads
  `req.session.viewmode` and `req.session.currentNode` after a login
  ([webserver.js#L3370-L3384][sso-ws-viewmode]), but only the password form sets `viewmode` (from
  its POST body, [webserver.js#L1734][sso-ws-formviewmode]), the code that set `currentNode` is commented out, and
  `handleStrategyLogin` sets neither. The page itself reads `gotonode` from its own URL alone
  ([default.handlebars#L4265-L4268][sso-ui-gotonode]).
- **`unknownUserRootRedirect`** sends a root request without a session to the URL it names, with
  the request's query appended, `state` and `duo_code` taken out
  ([webserver.js#L3158-L3162][sso-ws-unknownredirect], [getQueryPortion,
  webserver.js#L10951-L10971][sso-ws-query]); a
  path ending in `/login` is left alone, for accounts with a password. Pointed at `/auth-oidc` it
  skips the sign-in page, and the query reaches `auth-oidc`, which ignores it as above: the page
  still opens on the device list **(run)**.
- **SAML keeps it.**
  - `auth-saml` turns its own query into a `RelayState` URL of the server's root
    ([webserver.js#L7909-L7926][sso-ws-saml]), and passport-saml sends `req.query.RelayState` to the identity
    provider with the request ([strategy.ts#L130-L139][ps-relaystate]).
  - `handleStrategyLogin` follows a `RelayState` that the identity provider posts back when it has
    the same origin and path as the server's own root URL, and keeps its path and query alone
    ([webserver.js#L3127-L3134][sso-ws-strategy-redirect]). The root URL is the one MeshCentral makes for
    itself ([generateBaseURL, webserver.js#L6833][sso-ws-baseurl]), which in the run named the server without
    the port the browser used (`https://meshcentral.test/` for `:55443`): both sides use it, so it
    did not matter.
  - So a link straight to `<domain url>auth-saml?gotonode=…&viewmode=…` keeps the target, and so
    does every link when the domain's `unknownUserRootRedirect` is `/auth-saml` **(run)**.
  - A SAML account is `user/<domain id>/~saml:<NameID>` ([webserver.js#L8632-L8633][sso-ws-samluser]), another
    account than the `~oidc:` one of the same person (9.8), with its own rights. The SAML strategy
    has none of the OIDC strategy's group sync.
- **A device share link needs no sign-in.** `sharing?c=…` is served from the share's record alone,
  without looking at the session ([webserver.js#L4568-L4697][sso-ws-sharing]): a browser with no MeshCentral
  cookie gets the share's viewer of the device **(run)**.
- **Within MeshCentral**, OIDC has no way to carry the target without a code change, such as
  keeping the query in the session at `auth-oidc` and appending it in `handleStrategyLogin`, as
  `RelayState` does for SAML. Outside it, only a `login=` cookie in the link would (9.2), and that
  needs the server's `LoginCookieEncryptionKey`, which signs in as every account. Login tokens are
  made only by their own account (9.3). The help desk's answer is the share link (9.5, ADR 0014),
  which needs no MeshCentral sign-in; the add-on's other links wait for the agent to open them
  again once signed in (`addons/meshcentral/README.md`, *After a sign-in through an identity
  provider*).

**The run** (2026-12-09). The development Keycloak 26.8.2 and MeshCentral 1.3.2 of `compose.yaml`,
under a Compose project of their own, with a realm of their own (a user, an OIDC client and a SAML
client) and Keycloak listening at `http://keycloak.test:55080` both for the browser and for
MeshCentral's container (a network alias); headless Edge driven over the DevTools protocol, with
both names mapped to 127.0.0.1. For each configuration of the default domain, the account was
signed in once through Keycloak and given rights on the seeded device group, then MeshCentral's
cookies were deleted and Keycloak's kept (MeshCentral's session ended, the identity provider's
still alive), and the add-on's link to web-01's Desktop (`?gotonode=<hex id>&viewmode=11`) opened:

| The domain signs in through | The browser goes | And lands on |
|---|---|---|
| A password, on its sign-in page | `/?gotonode=…` (the sign-in page), `POST /?gotonode=…&viewmode=11` | web-01's Desktop |
| OIDC, its sign-in page's button | `/?gotonode=…` (the sign-in page), `/auth-oidc`, Keycloak, `/auth-oidc-callback?state=…&session_state=…&iss=…&code=…`, `/?state=…&session_state=…&iss=…&code=…` | the device list |
| OIDC, `unknownUserRootRedirect` `/auth-oidc` | `/?gotonode=…`, `/auth-oidc?gotonode=…&viewmode=11`, Keycloak, the callback, `/?state=…&session_state=…&iss=…&code=…` | the device list |
| SAML, `unknownUserRootRedirect` `/auth-saml` | `/?gotonode=…`, `/auth-saml?gotonode=…&viewmode=11`, Keycloak with `RelayState`, `POST /auth-saml-callback`, `/?gotonode=…&viewmode=11` | web-01's Desktop |

With the MeshCentral session still there, the same link opened web-01's Desktop at once, and a
share of web-01 made with `meshctrl DeviceSharing`, opened without any MeshCentral cookie, showed
the share's viewer with no sign-in. The paths are the requests the browser made; the page then
rewrites its own address, which keeps neither `iss` nor the hex `gotonode`. The password sign-in
was the server administrator's, with the OIDC configuration, whose sign-in page offers both.

### 9.8 How an OIDC account is named

All **(source only)**, except where marked.

- **The `sid`.** `oidcCallback` sets `sid` to `~oidc:` plus the profile's `sub`; without `sub` it
  uses `oid`, then `email`, then `upn` ([webserver.js#L8944-L8963][sso-ws-oidc-sid]).
  - `custom.claims.uuid` names another claim, which then takes precedence (schema
    [#L4163][sso-schema-claims]).
  - The profile is what the library passes. Without one, MeshCentral decodes the ID token's payload
    instead ([#L8923-L8942][sso-ws-oidc-idtoken]).
- **The user id.** `handleStrategyLogin` builds it as `'user/' + domain.id + '/' + sid`, without
  lowercasing ([#L2981][sso-ws-oidc-userid]): `user//~oidc:<sub>` in the default domain.
- **New accounts.** One is created only when `newAccounts` is `true` for the domain or for the
  strategy ([#L2983-L2997][sso-ws-oidc-new]); otherwise the login fails with "Unable to create
  account". Name and e-mail are updated at each login ([#L3072-L3075][sso-ws-oidc-update]).
- **Matching a help desk agent.** An agent linked to the identity provider's `sub` S maps to
  `user/<domain id>/~oidc:S`, provided that:
  - MeshCentral uses the same identity provider and no `custom.claims.uuid`;
  - the provider gives both clients the same `sub`. Providers that issue pairwise subject
    identifiers give each client a different one **(unconfirmed: depends on the identity
    provider)**.

### 9.9 Options for the add-on

These are the designs the source allows. Choosing among them is the project's decision.

| | A. Agent's own session (today) | B. `login=` cookie per click | C. Share link per click | D. Login tokens |
|---|---|---|---|---|
| Who makes the access | the agent signs in to MeshCentral | the holder of `LoginCookieEncryptionKey` mints `{u: "user/<domain>/~oidc:<sub>", a: 3, expire: 1, once: <random>}` | the add-on's account, with `createDeviceShareLink` | only the agent's own session |
| What it opens | the agent's full session | the agent's full session, with `gotonode`/`viewmode` | one device, the chosen views, optionally view-only | the agent's full session |
| Lifetime | the browser session (`sessionTime`) | the cookie: minutes, as chosen; the session: like A | the share's end, which also ends a running session | the token's expiry (web form only) |
| Replay | none | refused only with `once`, in one server's RAM | reusable until the end, or until removed | reusable until expiry |
| Bound to a person | yes | yes, the MeshCentral account named | no: a bearer link with a guest name | yes |
| MeshCentral's audit | login event, relay events of the agent | relay events of the agent; no login event | share events and relay events under the add-on's account, with the guest name | login event with the token name |
| A stolen secret gives | one agent's session | the key: **every account, administrators included**, for good, until the key is rotated and the server restarted; a cookie: one agent's session within its window | the link: that device and those views until the end | the token: that agent's account |
| Rights it needs | the agent's | an account per agent, with an existing `~oidc:` user | Remote Control + Sharing for the add-on's account on every group (section 2 asks for Device Details only) | the agent's |

- **A** keeps today's design. It loses the target after an OIDC login (9.7) unless the agent
  clicks again; with SAML, links to `auth-saml?…`, or `unknownUserRootRedirect` set to
  `/auth-saml`, keep it.
- **B** gives per-click single sign-on with a short, single-use cookie. But it puts a secret
  equal to every MeshCentral account into whatever mints the cookies, which reverses section 1's
  advice that the add-on should never hold the key (advice written for the add-on's own login).
  - Weak points: there is no login event, the replay check is per server and lost on restart,
    and the cookie stays in the address bar until it is used up.
  - A separate, minimal minting service would narrow the exposure without removing it.
  - It also depends on the `allowLoginToken` question in 9.2.
- **C** is the only design that limits the session to one device and one view, and holds no
  all-powerful secret.
  - The add-on's account needs Remote Control and Sharing everywhere, so a stolen add-on token
    could open any device.
  - Links are anonymous bearer links, and MeshCentral attributes every session to the add-on's
    account (the agent shows only as the guest name), so the help desk must keep its own record
    of who clicked.
  - The consent flags may prompt the user at the device.
  - Removing the share after use ends the session.
- **D** does not fit per-click access: tokens are per account and made only by their owner, so
  each agent would have to hand the help desk a long-lived secret for their own account.

## Open points

- **Token sessions are not limited.** Over control.ashx a token session has its account's full
  rights, can create more tokens, and is not cut off when the token expires or is revoked; expiry
  and revocation are checked only at connect **(run)**. Least privilege rests on the account. The
  README should say to revoke the token *and* restart the add-on to cut access at once.
- **Wrong credentials can block the add-on's whole IP range** after 10 failures in 10 minutes. A
  revoked or expired token is refused like a wrong password (`noauth-2d`) **(run)**, and counts
  the same **(source only)**. The reconnect backoff must treat `noauth` as permanent until the
  configuration changes.
- **Serial coverage.** The serial-number rule, an order per operating system with placeholder
  values discarded, and the wait for system info before a device's first supply are settled in
  #141. The core also matches by *name*, so devices named like other add-ons' assets will propose
  links too (`sdk/README.md`, "Link proposals").
- **Losing access versus deletion.** Devices vanish from `nodes` both when deleted and when the
  account loses its link, and `deletemesh` sends no per-device `removenode`. What retires an
  asset then is settled in
  [ADR 0011](../adr/0011-an-add-on-leaves-alone-what-it-no-longer-sees.md).
- **Paging (`maxDeviceView`)** hides events of devices outside the session's page. Detect it from
  `serverinfo.maxdeviceview`, which is present exactly when the domain sets it **(run)**, and
  report it in the add-on's state.
- **`loginKey` (3FA URL key)** domains need `?key=` on control.ashx and on every UI link, which
  would put a shared secret into the links agents see. Support it only in the WebSocket URL, or
  refuse such domains. `serverinfo` does not show it; a connection without the key is refused
  with `cause: "noauth"`, `msg: "nokey"` before authentication, which tells it apart from wrong
  credentials **(run)**, and does not count as a failed login **(source only)**.
- **`force2factor`** domains (1.3.2) need a second factor set up once on the add-on's account.
- **TLS.** MeshCentral usually runs with a self-signed certificate, which meshctrl simply does not
  verify. Offer a CA file or a pinned certificate hash (`serverinfo.tlshash` is SHA-384). The
  server's own root (`meshcentral-data/root-cert-public.crt`) works as that CA file **(run)**.
- **Test devices.** Route 1 (a local device, with `WANonly` off) and route 2 (`--dbimport` of
  hand-made records) work and are in the recipe, while `--dbmerge` cannot add devices **(run)**.
  Route 3 (MeshAgent `-connect` in a container on GitHub runners, DMI readability, the GitHub
  download of MeshAgent binaries) is unconfirmed and needs a spike before the plan depends on it;
  the recipe turns MeshAgent downloads off.
- **`ARGS` in the container entrypoint** passes one flag only (`--flag` or `--flag=value`), and
  anything with a space stops the server with `Invalid argument` **(run)**. Settings go in
  `config.json`, and one-shot admin commands override the entrypoint.
- **Link after an external login** (OIDC/SAML) keeping `gotonode`: answered in
  [9.7](#97-after-an-oidc-login) (OIDC loses it; SAML keeps it through `auth-saml?…`, which
  `unknownUserRootRedirect` can make every link go through).
- **Liveness ping:** `{"action":"ping"}` gets `{"action":"pong"}` **(run)**.
- **The recipe on ubuntu-latest.** It ran under Podman on a developer machine, not yet with
  Docker or Compose on a GitHub-hosted runner; #138 does that.

[head]: https://github.com/Ylianst/MeshCentral/tree/f606944569b0a49ac09978e0ddc31375608d9dc2
[doc-meshctrl]: https://docs.meshcentral.com/meshctrl/
[ws-control]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L7648-L7672
[mc-domainurl]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1615
[ws-origin]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L6849-L6857
[ws-wsauth]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L9359-L9407
[ws-wsauth-query]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L9408-L9526
[ws-wsauth-cookie]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L9529-L9555
[ws-wsauth-header]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L9558-L9660
[ws-inner]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L9169-L9195
[mctl-connect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshctrl.js#L1365-L1425
[mctl-logintokens]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshctrl.js#L1472-L1483
[mctl-addusertogroup]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshctrl.js#L1696-L1717
[mu-serverinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L665-L669
[ws-maxinvalid]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L11013
[ws-setbad]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L11076-L11125
[mu-createtoken]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L5439-L5484
[mu-logintokens]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L5402-L5437
[ui-tokendlg]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L14875-L14911
[ws-authenticate]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L610-L637
[ws-2fa]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L1120-L1143
[ws-formtoken]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L1728-L1732
[mu-handleevent]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L433-L494
[mc-ltk]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1110-L1111
[mc-showltk]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L3984-L3996
[mc-getlt]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L3959-L3982
[mu-rights]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L40-L81
[ws-viewable]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L10132-L10161
[mu-nodes]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L734-L905
[mu-lastconnect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L7135-L7150
[mu-lastconnects]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L7153-L7186
[mu-getsysinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L7013-L7097
[mu-getnetinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L6993
[mu-getnetinfo-whole]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L6988-L7009
[mu-devdetails]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L5487-L5836
[ui-p20details]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L16055
[ui-p20details-set]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L16302
[mu-addmeshuser]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L6279-L6300
[mu-addmeshuser-resub]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L6361
[ws-allmesh]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L10018-L10048
[ws-subscribe]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L5406-L5427
[mu-force2fa]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L706-L720
[ws-force2fa]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L1158-L1168
[mu-meshes]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L7196-L7199
[mu-createmesh]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2270-L2330
[mu-createmesh-ev]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2320
[mu-paging]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L9033-L9041
[ma-addnode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L923-L937
[ma-coreinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L1985-L2001
[ma-nodeid]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L548
[ma-dbnodekey]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L1255-L1256
[agenttypes]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agenttypes.js
[mc-connstate]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2843-L2849
[mc-lc-connect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2885-L2892
[mc-lc-disconnect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2962-L2972
[ma-sysinfo-ask]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L1111-L1113
[core-sysinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/meshcore.js#L2173-L2178
[core-getsysinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/meshcore.js#L2394-L2467
[ma-sysinfo-save]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L1510-L1527
[ma-netinfo]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L1364-L1390
[ci]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js
[ci-win]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L522-L559
[ci-linux]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L69-L213
[ci-mac]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L726-L745
[ci-linux-df]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L204-L209
[ci-mac-memory]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L768-L798
[ci-mac-df]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L839-L862
[ci-exports]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L953-L965
[ci-trim]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/modules_meshcore/computer-identifiers.js#L17-L24
[mu-subscribe]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L496-L497
[ws-targets]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L10253-L10271
[mu-deletemesh]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2347-L2462
[ipkvm-listen]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshipkvm.js#L41
[db-expire]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/db.js#L178-L292
[db-default]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/db.js#L1370-L1380
[ws-meshinstall]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L6350-L6377
[linux-connectargs]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/meshinstall-linux.js#L94-L102
[mc-dbmerge]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1449-L1509
[mu-addlocal]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2760-L2797
[ma-changenode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L2156
[mu-removenode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L3085
[ma-tempremove]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshagent.js#L116-L130
[mu-movenode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2977-L2982
[mc-nodeconnect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2887
[mc-nodedisconnect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2991
[mu-removedevices]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2990
[ui-tabs]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L234-L244
[ui3-tabs]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default3.handlebars#L401-L405
[ws-viewmode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L3370-L3376
[ui-gotonode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L4259-L4310
[ui3-gotonode]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default3.handlebars#L5172-L5175
[ui-newwindow]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L20620
[ui-parseargs]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/views/default.handlebars#L1768
[common-args]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/public/scripts/common-0.0.1.js#L116-L131
[ws-loginredirect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L1745-L1751
[ws-query]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L10951-L10959
[docker-readme]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/docker/README.md
[docker-wf]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/.github/workflows/docker-alpine.yml#L107-L115
[docker-entry]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/docker/entrypoint.sh#L384-L404
[docker-entry-run]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/docker/entrypoint.sh#L418
[mc-createaccount]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1121-L1145
[mc-adminaccount]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1184-L1197
[mc-dbimport]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1408-L1432
[ws-msh]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L7006-L7058
[linux-connect]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/meshinstall-linux.js#L158-L190
[agent-defaults]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agents/agent-defaults.json
[agentbuilds]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agentbuilds.js#L388-L395
[mc-agentdefaults]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L2006-L2013
[c-token]: https://github.com/Ylianst/MeshCentral/commit/56ba656b
[c-token-ctl]: https://github.com/Ylianst/MeshCentral/commit/acdea410
[c-devdetails]: https://github.com/Ylianst/MeshCentral/commit/4aebddd1
[c-detailsright]: https://github.com/Ylianst/MeshCentral/commit/b96c88f1
[c-chassis]: https://github.com/Ylianst/MeshCentral/commit/d7ef488e
[ws-health]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/webserver.js#L7645
[mu-wanonly]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L2253
[mu-serverinfo-mdv]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L663
[mu-ping]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L7201-L7202
[cert-san]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/certoperations.js#L714-L737
[mc-args]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L147-L190
[mc-dbexport]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshcentral.js#L1389-L1397
[db-filtered]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/db.js#L3135-L3149
[agentbuilds-settings]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agentbuilds.js#L395
[agentbuilds-enabled]: https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/agentbuilds.js#L514
[sso-tag]: https://github.com/Ylianst/MeshCentral/tree/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4
[sso-doc-embed]: https://docs.meshcentral.com/meshcentral/
[sso-mc-key]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L2212-L2228
[sso-mc-genkey]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4055-L4058
[sso-mc-encode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4061-L4071
[sso-mc-cli]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L1110-L1111
[sso-mc-getlt]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L3958-L3996
[sso-mc-decode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4119-L4129
[sso-mc-once]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4082-L4105
[sso-mc-invkey]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L2230-L2237
[sso-mu-logincookie]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L7189-L7194
[sso-mu-idle]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L634-L640
[sso-mu-createtoken]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L5439-L5484
[sso-mu-share]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4687-L4845
[sso-mu-share-p]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4700
[sso-mu-share-max]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4717-L4722
[sso-mu-share-rights]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4732-L4758
[sso-mu-share-vo]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4759-L4760
[sso-mu-share-cookie]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4783-L4787
[sso-mu-share-entry]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4802-L4807
[sso-mu-share-event]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4808-L4824
[sso-mu-share-rm]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4551-L4685
[sso-mu-adddeviceuser]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L6130
[sso-ws-authcookie]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3392-L3393
[sso-ws-login]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3241-L3254
[sso-ws-sessionip]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7497
[sso-ws-cookieip]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L11304-L11309
[sso-ws-loginevent]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L1688-L1702
[sso-ws-locked]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3357-L3369
[sso-ws-root]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3142
[sso-ws-unknownredirect]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3158-L3162
[sso-ws-session]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7280-L7294
[sso-ws-urlswitch]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3599
[sso-ws-wsauth-cookie]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L9529-L9555
[sso-ws-formtoken]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L1728-L1732
[sso-ws-expire]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3148-L3149
[sso-ws-tokencheck]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3197-L3203
[sso-ws-urlpass]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3176-L3196
[sso-ws-headers]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7440-L7487
[sso-ws-feat32]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3643
[sso-ws-origin]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L6849-L6857
[sso-ws-node]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3381-L3383
[sso-ws-passlogin]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3782
[sso-ws-sharing]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L4568-L4697
[sso-ws-share-ip]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L4681
[sso-ws-oidc]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7864-L7907
[sso-ws-strategy-redirect]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3125-L3135
[sso-ws-saml]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7909-L7926
[sso-ws-oidc-sessionkey]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L8813
[sso-ws-viewmode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3370-L3384
[sso-ws-formviewmode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L1734
[sso-ws-oidc-sid]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L8944-L8963
[sso-ws-oidc-idtoken]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L8923-L8942
[sso-ws-oidc-userid]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L2981
[sso-ws-oidc-new]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L2983-L2997
[sso-ws-oidc-update]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L3072-L3075
[sso-mr-relaylog]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L590-L604
[sso-mr-guest]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L1026-L1058
[sso-mr-start]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L161-L181
[sso-mr-expire]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L763-L776
[sso-mctl-key]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshctrl.js#L1398-L1425
[sso-mctl-encode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshctrl.js#L2997-L3005
[sso-mctl-share]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshctrl.js#L1921-L2012
[sso-mctl-consent]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshctrl.js#L1944-L1966
[sso-ui-start]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L4259-L4310
[sso-ui-refresh]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L1961
[sso-ui-refresh2]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L1989-L1998
[sso-ui-idle]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L2569-L2572
[sso-ui-urlargs]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L1748-L1762
[sso-ui-replace]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L8493-L8498
[sso-ui-framebust]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L1740-L1746
[sso-ui-hide]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L1789-L1796
[sso-ui-nodes]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L2361
[sso-ui-back]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L2184
[sso-login2]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/login2.handlebars#L110-L115
[sso-login1]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/login.handlebars#L87-L92
[sso-schema-alt]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L448-L452
[sso-schema-frame]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L461-L476
[sso-schema-frame-domain]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L3158-L3168
[sso-schema-hide]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L1599-L1603
[sso-schema-share]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L1623-L1635
[sso-schema-claims]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral-config-schema.json#L4163-L4180
[sso-ui3-urlargs]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default3.handlebars#L2476-L2487
[sso-ui3-replace]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default3.handlebars#L9634-L9639
[sso-ui3-framebust]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default3.handlebars#L2466-L2470
[sso-ui3-nodes]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default3.handlebars#L3238
[sso-ws-multiplex]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L7691-L7697
[sso-mdm-remove]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshdesktopmultiplex.js#L1052
[sso-mdm-expire]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshdesktopmultiplex.js#L1384-L1398
[sso-mr-consent]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L264-L265
[sso-mr-consent-2]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L286-L287
[sso-mdm-consent]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshdesktopmultiplex.js#L1138-L1139
[sso-mr-ended]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshrelay.js#L796-L818
[sso-mdm-left]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshdesktopmultiplex.js#L295
[sso-share-desktop]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/sharing.handlebars#L62-L64
[sso-share-terminal]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/sharing.handlebars#L121-L122
[sso-mu-purge-mesh]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4512-L4515
[sso-mu-purge-list]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4588-L4589
[sso-mu-purge-remove]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4651
[sso-mu-purge-create]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshuser.js#L4834
[sso-mc-oidcmodule]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4567
[sso-mc-samlmodule]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/meshcentral.js#L4568
[sso-doc-oidc]: https://docs.meshcentral.com/meshcentral/openidConnectStrategy/
[sso-issue-2407]: https://github.com/Ylianst/MeshCentral/issues/2407
[sso-pr-8275]: https://github.com/Ylianst/MeshCentral/pull/8275
[oc-pickcb]: https://github.com/panva/openid-client/blob/v5.7.1/lib/client.js#L44-L60
[oc-callbackparams]: https://github.com/panva/openid-client/blob/v5.7.1/lib/client.js#L377-L378
[oc-start]: https://github.com/panva/openid-client/blob/v5.7.1/lib/passport_strategy.js#L84-L94
[oc-session]: https://github.com/panva/openid-client/blob/v5.7.1/lib/passport_strategy.js#L95-L123
[ps-relaystate]: https://github.com/node-saml/passport-saml/blob/v3.2.4/src/passport-saml/strategy.ts#L130-L139
[sso-ws-query]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L10951-L10971
[sso-ws-baseurl]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L6833
[sso-ws-samluser]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/webserver.js#L8632-L8633
[sso-ui-gotonode]: https://github.com/Ylianst/MeshCentral/blob/01f2d97fd818bbc7c7bb61a0d93c580e8eb10ba4/views/default.handlebars#L4265-L4268
