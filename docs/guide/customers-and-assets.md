# Customers and assets

Changing what this page describes needs the permission **Manage customers** or, for assets and
services, **Manage the catalog**. Reading it needs none.

## Customers

**Customers** lists the customers of your customer access. A customer's page has the tabs
**Details**, **Sites and requesters**, **Assets**, **Services** and **SLA**.

The help desk's own organization is a customer too. It has its own tickets, among them the
[parent tickets](tickets.md#one-failure-several-customers), and uses every service.

Customers are added by hand with **Add a customer** or, many at once, with **Import from CSV files**
([Importing](../importing.md)). Both need access to all customers.

- **Mail domains** decide whose mail opens tickets: a message from an unknown sender at one of the
  domains opens a ticket for the customer and registers the sender as its requester. Only an agent
  with access to all customers adds one.
- **External references** are the names other systems give the customer, such as a host group in
  Zabbix. Add-ons bring in the assets of the groups named here, and imports recognise the customer by
  them. Where an add-on lists the names of its system you pick one from the list, which needs access
  to all customers.
- **Offboard customer**, for one the help desk no longer serves: its history stays, it gets no new
  tickets, and its messages wait in the inbox. **Bring the customer back** undoes it.

## Sites

A site is a place where the customer works. Requesters and assets can each be at one, and a ticket is
at the sites of its assets or, without assets, at its requester's. A site that is no longer used is
retired: it stays visible, but gets no new requesters or assets.

## Requesters

A requester belongs to one customer and has one or more e-mail addresses: a message from any of them
identifies them. Their page also shows their tickets, the assets they hold and when they last signed
in to the portal.

- A key requester speaks for the customer. They receive the announcements, and the replies on
  tickets without a requester, at the address you choose. In the portal they see every ticket of the
  customer.
- **Mark as departed**, for someone who left the customer: their history stays, no ticket is opened
  for them, and their messages wait in the inbox. The assets they hold lose their holder, and they
  stop being a key requester. **Bring back** opens tickets for them again, once they have an address
  of their own; it gives back neither of the two. Someone who goes to another
  customer becomes a new requester there, and can keep their address.
- **Merge**, for two requesters of a customer who are one person. It cannot be undone.
- **Wrong customer** moves a requester who was given to the wrong one, with all their tickets, closed
  ones included. The assets they hold stay with their customer.

Removing an address ends at once the portal sessions opened with it.

With a list of customers as your access, you give a requester a new address only at one of the
customer's mail domains. You can also pass them the address of a requester who departed from another
of your customers.

## Assets

An asset is something a customer owns that the help desk looks after. It has a kind, and optionally a
serial number, a site and a holder, the requester who uses it. An asset whose kind moves with its
holder, such as a laptop, is where its holder is.

**Assets** lists those of all your customers by their state now: with a problem, with a warning, no
answer, fine or without add-ons. An asset's page shows its details, its tickets, its remote sessions
and its live details, which its add-ons give at that moment and the help desk does not store. When an
add-on does not answer in time they are unavailable, and nothing else changes.

Assets are entered by hand, imported or supplied by an add-on. One that an add-on supplies changes in
the add-on's system, which also retires it: here you give it only a holder. An asset is retired, not
deleted: it stays on its tickets, but no other ticket or service can link it.

### The same asset twice

When an add-on would supply an asset the customer seems to have already, by hardware UUID, serial
number or name, it creates nothing, and the customer's **Assets** tab shows a link proposal:

- **Accept** links the add-on to the asset that is there. The add-on then shows its live details, and
  changes nothing of it.
- **Discard** makes the add-on create an asset of its own the next time.

For two assets that no proposal matched, **Link to another asset…** on the page of the one an add-on
supplied links it into the other and retires it. Its tickets that are not closed, its services, its other
add-ons, its open link proposals and, if the other has none, its holder pass over. It cannot be undone.

### Remote access

Where an add-on offers it, **Desktop**, **Terminal** and **Files** open on the asset in a new window,
from its page or from a ticket. It needs the permission **Control assets remotely**, which only the
Administrator has until another role is given it. For a device that is offline they are shown but not
offered.

Every session is recorded, and so is every refused attempt with its reason. Nobody changes or deletes
the record. A session opened from a ticket shows in that ticket's conversation, and an asset's page
lists its own.

## Services

A service is something the help desk provides to several customers, such as hosted mail. Its page says
which customers use it and which assets it runs on. A ticket can link the services its customer uses,
and an announcement from a parent ticket reaches the customers that use the services it links. A
customer stops using a service only once none of its tickets refers to it.

With a list of customers as your access you see every service, but only your customers among those
that use it, and their assets among those it runs on. Adding, changing and retiring services needs
access to all customers.
