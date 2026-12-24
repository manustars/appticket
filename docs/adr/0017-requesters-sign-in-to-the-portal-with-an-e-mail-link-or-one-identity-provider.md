# Requesters sign in to the portal with an e-mail link or one identity provider

Requesters get a portal, where they open tickets of their own with a topic (ADR 0016), follow
them and reply; a key requester follows every ticket of their customer and reads its whole
conversation with their customer's people and the help desk, the replies sent to their colleagues
included, since they speak for their customer; what another customer's people wrote on a ticket
moved without them is not shown to any requester. Parent tickets, which carry the messages of
several customers, are never shown there, only each customer's child. Until now requesters had no
access to the product and only exchanged messages.

A requester signs in in one of two ways, both open to every requester. A link sent by e-mail to
one of their addresses, valid for 15 minutes and once, needs nothing new from anyone, since
requesters are already known by their addresses. An identity provider for requesters, at most one
OpenID Connect provider per installation and apart from the agents' one, such as a realm the help
desk keeps for its customers' people, lets those it has accounts for sign in with them; it is
configured with the deployment like the agents' (ADR 0008), and the installation can switch the
e-mail link off.

Either way the person is recognised by the same rule as an incoming message: an address of a
requester leads to that requester, a domain registered on a customer creates a requester of that
customer, and anything else is refused, answered as if the address existed, so that the page tells
nobody who is registered. From the identity provider only a verified address counts, and the
provider's stable identifier links the requester after the first time; the provider never says
which customer a person belongs to, nor changes a requester's name or addresses, and an
authorized group can limit who enters, as for agents. A departed requester, or one of an
offboarded customer, cannot sign in.

A requester's session follows the agents' rules (ADR 0013), apart from them: a person who is both
agent and requester signs in to each separately. It ends at once when the requester departs, is
moved, is merged into another, or their customer is offboarded, and when the address it was opened
with is no longer theirs, unless their identity at the provider keeps it. Requests for e-mail links
are slowed and refused like failed sign-ins, with the same settings but counted apart from them, and
a new link voids the one before. Links to addresses of a registered domain that lead to no requester
yet are limited per domain too, by a setting of their own, so that made-up addresses of one domain
asked for from many network addresses do not flood the customer's mailbox; the answer stays the
same, and a requester's addresses are never counted per domain.

## Considered options

- **Passwords for requesters.** Another secret for people who write to the help desk a few times
  a year, and resets that come back as tickets; the e-mail link proves the same address the help
  desk already answers.
- **An identity provider for each customer**, so that a customer's people sign in with their own
  company accounts. Wanted later, but it needs configuration per customer and choosing the provider
  from the address; one provider for requesters covers the help desk's realm for customers now,
  and providers per customer can be added beside it.
- **The customer from the identity provider**, such as one group per customer. Whoever manages the
  provider would decide whose tickets a person sees; the product decides this for messages already,
  by address and domain, and the portal follows the same rule.
- **The agents' identity provider for requesters too.** It holds the help desk's staff; mixing
  customers' people into it would make the authorized group the only wall between them and the
  agents' side.
- **Requests for links counted with agents' failed sign-ins**, as the first portal did. Requesters
  then hold agents back: behind a reverse proxy the core does not trust, every request counts
  under the proxy's address, and a few requests for links from all requesters together refuse
  every agent's password sign-in; wrong passwords typed for an address also held back links to it.
  Counted apart, with the same settings, each limit still bounds what it guards.
- **Every link to a registered domain counted per domain**, its requesters' addresses included.
  A flood of made-up addresses would then hold back the customer's own people too; counting only
  addresses that lead to no requester yet bounds the flood and leaves them alone. Counting when the
  request comes, as per address, was not taken either: only looking the address up tells a new
  address of a registered domain apart, and the answer comes before that.
