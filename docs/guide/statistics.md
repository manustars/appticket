# Statistics

**Statistics** is for every agent, on the customers of their customer access. Choose a period, and
filter by customer, topic, priority and origin. The tabs are **Overview**, **SLA**, **Times**,
**Customers and assets** and **Team**.

Some figures count the tickets at this moment, whatever the period, such as **Open now** and **At risk
now**: the page says which. It also says from which day its figures are complete, as the changes of a
ticket's state were not recorded before the help desk ran release 0.5.0.

## SLA hours and clock hours

Times count in **SLA hours**, those of each ticket's SLA and of the default SLA for a ticket without
one, or in **Clock hours**, nights and closed days included. While there is no SLA they count by the
clock. Deadlines always count in the hours of their SLA.

## Figures per agent

They are off until the help desk turns them on ([Administration](administration.md#figures-per-agent)).
While they are on, every tab says so and since when, to every agent. **Team** then shows you the
tickets assigned to you, and the whole page can be filtered on you. With the permission **See the
figures of other agents** the same goes for every agent, on your customers.

They count tickets, in the order of the agents' names, never ranked. The page filtered on an agent
counts the tickets assigned to them now, and tells no times and no deadlines, neither on paper nor in
its CSV file, to anyone.

## The CSV file

**Export CSV** makes a file with a row for each ticket opened in the period, for the filters of the
page, with what became of the ticket since.

- Its columns and fixed words are those of the API in every language. Its decimals and topics are in
  yours.
- Times are in hours, counted as the page is set to count them. Those an SLA gave are in the hours of
  that SLA, also in a file whose name ends in `_clock-hours`.
- Of several deadlines of a kind, as after a change of priority, it tells the last, and one that ended
  as neither met nor missed only where there is no other. The **SLA** tab counts them all, so a count
  made on the file can find fewer missed.
- Of a deadline from before the ticket moved to another customer it says only what the ticket does:
  when it was due and whether it was met or missed, not the time the other customer's SLA gave.
- A ticket opened before the help desk kept changes of state has no times, and says whether it was
  reopened, or its priority changed, only where that is known.
- The replies of a resolved ticket are those until its solution.
- An apostrophe stands before each `=`, `+`, `-` or `@` that would start a cell in a title or a name,
  so that a spreadsheet reads a text and not a formula.

**No file has a ticket's assignee beside its times.** Made without the filter on an agent, it has the
times and no column for the assignee, whoever makes it and whether figures per agent are on or off.
Filtered on an agent it has the same columns, with those of times and deadlines, `first_response_at`
and `solution_at` empty; its name ends in `_without-times-and-deadlines`; and it has a last column,
`assignee`, only for who has the permission to see other agents' figures.

A file has at most 32 MB, over a hundred thousand tickets with titles of usual length: beyond that,
choose a shorter period or a filter. Two are made at a time, counting those still being downloaded.
Another export waits up to 30 seconds for its turn, and is then asked to try again in a minute. A file
that takes over three minutes to make, also because the database no longer answers, is given up. A
download that takes nothing for 30 seconds, or lasts over five minutes, is broken off.

## The PDF

**Export PDF** opens the browser's print dialog with every tab, for the period and the filters of the
page and with what you see there, figures per agent included. The help desk keeps nothing of it. Of a
long list it has the first ten rows, and says how many there are. It holds the names of requesters and
the titles of tickets, so look at it before you give it to someone outside the help desk.

The browser's own print command prints only the tab on the page, and says so.

## The report for a customer

Filtered on a customer, the page offers **Report for the customer**, as a PDF and as a CSV file, made
to be sent. It has that customer's volumes, times, shares and missed deadlines, with its SLA in words.
It leaves out the **Team** tab, every agent's name, the inbox, the tickets at risk, the names of
requesters and those of the SLAs, whatever is turned on. It is not made while the page is filtered on
an agent.

- The titles of the customer's tickets are in it as agents wrote them, except those of parent tickets.
  A title is no place for what the customer should not read.
- With headers and footers on, the browser's print dialog adds the address of the page, which is the
  help desk's: switch them off there.
- The CSV file has the columns of the one above, and is named after the customer, as in
  `tickets_2026-03-01_2026-03-31_for-Brightfield.csv`. It does not tell when a deadline is due that is
  still to come, or that was set by the SLA of a customer the ticket was moved from.
