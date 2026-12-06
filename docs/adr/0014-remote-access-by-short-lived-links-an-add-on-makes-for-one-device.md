# Remote access by short-lived links an add-on makes for one device

Agents reach a computer from the help desk, such as its desktop through MeshCentral, without
signing in to the remote access tool again and without longer sessions anywhere (ADR 0013). The
help desk asks the add-on, at each click, for a link to that device and that view (desktop,
terminal or files) that ends after a while, 60 minutes unless the add-on is set otherwise, and opens
it in a window of its own. With MeshCentral the link is a device share link, which cuts the
tool's connections when it expires; MeshCentral 1.3.2 says when a guest's connection ends but not
through which share, so the remote session ends at the link's end, and the add-on removes the
share after that end ([research](../research/meshcentral.md#95-device-share-links)). The help desk
never shows the link nor keeps it.

The help desk decides who may open what, as it does for everything else (ADR 0008): a permission of
the role, remote control of assets, which only the Administrator has until an administrator gives
it to another role, and access to the asset's customer (ADR 0012). The core checks both and records
the remote session before it asks the add-on for the link. In the remote access tool the session
runs as the add-on's own account, with the agent's name as a label; so the help desk keeps its own
record of every remote session, refused attempts included: agent, asset, customer, view, start
and end, the ticket it was opened from and the tool's identifier of the share. Nobody changes or
deletes that record. It shows in the ticket's history; on the asset's page to every agent with
access to its customer, whatever the role allows, with the ticket only when that ticket's customer
is within the agent's access too; and in full, for agents with access to all customers, in
Administration.

Remote access is a capability of the add-on contract, so that other remote access tools can offer
it without changes to the core; MeshCentral offers it first. It is off unless the add-on's
configuration turns it on, since the add-on's account then needs remote control and sharing on the
device groups it reaches, where it otherwise reads device details only. The device's own consent
settings, such as asking the person at the computer, stay the tool's.

## Considered options

- **The agent's own session in the tool**, as the links did before. Each agent signs in to the tool
  again, and after a sign-in through an identity provider MeshCentral forgets which device was
  asked for.
- **A sign-in link minted per click for the agent's own account** (MeshCentral's login cookie). The
  agent would act as themselves, with the tool's own rights and audit, but whatever mints the links
  holds a key that signs in as any account of the tool, administrators included.
- **A plugin inside the tool that mints such links**, keeping the key out of the add-on. Not
  studied yet; it would be a component more to install in the tool.
- **The tool in a frame inside the help desk.** MeshCentral refuses to be framed unless it is set
  to allow it for every page, and cookies in a third-party frame depend on the browser.

## Consequences

- The add-on's account can reach every device of the groups it is given remote control on: its
  token on the core and its credentials for the tool are worth that much.
- The tool's own log shows the add-on's account; who acted is in the help desk's record, linked by
  the share's identifier.
