# Figures per agent are off until the help desk turns them on

The product gets statistics: volumes, times, deadlines met and missed (ADR 0019). Every agent
reads them, with no permission for the page, narrowed to the customers of their customer access
(ADR 0012): a customer outside it changes no number, as it appears in no list. Reading has never
needed a permission (ADR 0007), and an agent who works for three customers has as much use for
their figures as anyone.

Figures that single out an agent are another matter: tables per agent, the filter by agent, the
assignee in an export filtered on an agent. They measure a worker, and laws on monitoring workers
may apply to them (in Italy, article 4 of law 300/1970). The product cannot know which
obligations a help desk has, nor whether it has met them, so these figures are off in every
installation, new or upgraded. Whoever manages roles and has access to all customers turns them
on with an explicit step: it says that such laws may apply and that the help desk must check its
own obligations first, and it records who turned them on and when. The product gives no legal
advice and decides nothing for the help desk; it makes sure that the figures do not appear by
default and that someone answerable chose them.

Once they are on, nothing is hidden from the people measured. Every agent is told so on the
statistics page and sees their own figures. The figures of other agents need a new permission,
which the product puts in a ready-made role, Supervisor, made in a new installation and at the
upgrade. The role holds what the ready-made Agent role starts with and that permission, and
nothing that manages the installation; where a role of that name exists already the upgrade
leaves it alone and makes none. The help desk can change the role as any other, since the
product defines the permissions and the help desk the roles (ADR 0007).
Access to all customers stays on the agent: an agent with that role who is limited to some
customers sees the figures of agents on those customers only. Figures per agent never rank
agents: there is no order from best to worst. The page filtered on an agent, oneself included,
tells volumes, never times or deadlines: not how long their tickets took nor which deadlines were
met or missed, and the core leaves that out rather than the page. An export filtered on an agent
is without them too, and one made without that filter has them and does not say who each ticket
is assigned to, whoever makes it: no export names assignees beside times. A ticket still shows
its assignee and its times to every agent who can read it.

Exports are made by the core, not by the page that shows the figures, so that the same narrowing
and the same switch hold for a file as for the screen: an export filtered on an agent names the
assignee only to an agent with the permission. A report made for one customer carries no agent's
name at all, whatever is turned on: it is meant to be handed to the customer.

## Considered options

- **A permission for the statistics page.** The usual arrangement, with figures for managers only.
  The maintainer wanted every agent to see them: what they show of customers an agent can already
  read ticket by ticket, and the part that needs care is the figures per agent, not the page.
- **Figures per agent on from the start, behind the permission.** Less to do for a help desk that
  wants them, but an upgrade would then start measuring workers without anyone having decided it.
- **A setting of the deployment**, as many switches of an installation are. Whoever installs is
  not always who answers for the staff, and a line in a file records neither who chose nor when;
  the step in the product does, and shows the notice to the person who chooses.
- **A Supervisor who sees every customer**, as the word suggests. It would be a second way to
  widen an agent's customer access, beside the one ADR 0012 keeps on the agent.
- **A built-in Supervisor role**, fixed like the Administrator. The Administrator is fixed so that
  nobody is locked out; nothing of the kind holds here, and a help desk may want the permission in
  a role of its own.

## Consequences

- An agent with the permission still sees no figures per agent while they are off: the permission
  says who may see them, the switch whether they are there to see.
- Turning them on is recorded with who did it and when, so the help desk can show afterwards that
  it was a decision and whose.
