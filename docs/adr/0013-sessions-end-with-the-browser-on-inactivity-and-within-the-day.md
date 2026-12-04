# Sessions end with the browser, on inactivity and within the day

The help desk shows several customers' tickets, requesters and assets, and agents work on shared
or unattended computers. A session that outlives the browser, as one of 14 days did with a local
password and one of 12 hours through an identity provider, lets whoever reopens the browser in
again without a password. So an agent's session now ends at the first of three things: the browser
closing, since its cookie carries no expiry; a time without activity of the agent's (60 minutes
unless the installation says otherwise); and a maximum from sign-in (10 hours unless the
installation says otherwise), the same whether the agent signed in with a local password or
through an identity provider. Both limits are kept by the core, since browsers that restore their
previous session restore its cookies too.

Activity is what the agent does: opening a page, searching, saving, writing a reply, whose draft
is saved as they type. The refreshes the UI makes on its own, such as the list of tickets every
few seconds, are not activity, or an open tab would never end its session. The UI warns before
either limit with the time the core gives it, so that it holds across tabs: before the inactivity
limit, with a way to stay signed in, which is activity; before the maximum, which cannot be
extended. After either, the agent signs in again and comes back to the page they were on.

Signing out of the help desk also ends the session at the identity provider the agent signed in
through, when the provider offers it, so that on a shared computer the next person does not find
that session still open. The core keeps the ID token of the sign-in with the session for that
alone. A session that ends on its own ends only the help desk's: the provider's needs the agent's
browser, which may be gone by then, and has limits of its own.

Both limits are settings of the deployment, as the identity provider is (ADR 0008). This replaces
the sentence of ADR 0008 on how long a session lasts; single sign-on into other systems the help
desk links to, such as MeshCentral, is to come by short-lived access of its own, not by longer
sessions.

## Considered options

- **Longer sessions, here and at the identity provider**, so that agents and the systems they link
  to sign in less often. The convenience is paid for by whoever finds an open session on a
  computer left behind.
- **Different limits for a local password and an identity provider.** A local password was given
  the longer one only because nothing else bounded it; one limit for both is simpler to explain
  and to set.
- **Inactivity counted from any request.** The UI's own refreshes would keep every open tab
  signed in for good.
- **Remember me.** A session that outlives the browser on request brings back what this decision
  removes.

## Consequences

- Upgrading to the version that brings this ends every open session: the cookies it issued before
  are persistent.
- The setting for how long a session through an identity provider lasts is gone; a deployment that
  still sets it is refused with a message naming the new settings.
