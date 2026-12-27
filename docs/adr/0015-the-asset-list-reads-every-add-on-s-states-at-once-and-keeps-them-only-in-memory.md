# The asset list reads every add-on's states at once and keeps them only in memory

Agents look at assets across customers in one list, and want to see first those with a problem:
grouped by their state, counted at the top, with the number of assets with a problem beside the
list's entry in the navigation. The live details of an asset are asked one asset at a time, when
it is shown, within 2 seconds, at most 8 at a time per add-on; for hundreds of assets that is too
slow for the list and too heavy for the add-ons. So an add-on may also answer, in one read, the
state of every asset it supplies or is linked to, with a short line saying why in the agents'
languages and the views of remote access it offers on each. The core asks for it when an agent
looks at the list or at the count, waits for it at most 5 seconds, and keeps the answer in its own
memory for 30 seconds, shared by all agents, never in the database: what agents see stays what the
add-on says now, as for live details. An add-on that does not offer this read, or does not answer
it in time, leaves its assets without a state in the list, and the core does not fall back to
asking them one at a time there; on an asset's page and on a ticket the live details are asked as
before. On a customer's page, to name their open problems, they are asked of at most 20 of its
assets with a problem or a warning, 4 at a time, after each read of the list (#336),
but not in a window too narrow to show those names (#468).

## Considered options

- **The state of the assets on the page alone**, asked one asset at a time. Nothing to add to the
  contract, but no grouping, no counts and no number in the navigation, which were the point.
- **The core stores the states the add-ons send it as events.** The list would be fast and could
  sort and count without asking anyone, but the core would show what an add-on said some time ago
  as if it were now, would need to know when a state goes stale, and would store monitoring data
  the help desk does not own (ADR 0002, ADR 0005).

## Consequences

- An add-on that offers the read answers it from what it already knows, as its live details, and
  its summary line is written by the add-on, not composed by the core.
- With several replicas of the core each keeps its own 30 seconds, so two agents may see states up
  to that far apart.
