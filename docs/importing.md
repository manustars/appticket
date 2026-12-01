# Importing customers, sites, requesters and assets

Once the help desk runs ([First steps](deploy.md#first-steps)), its customers, their sites,
their requesters and their assets can come in from CSV files. The commands are shown for the
Kubernetes install, as in [Deploying the help desk](deploy.md); with Compose, run
`docker compose exec -T core hd …` where they have
`kubectl -n helpdesk exec -i deploy/hd-core -- hd …`
([First steps](compose.md#first-steps) of the Compose guide). An import in the UI is a
request of up to 10 MiB, which the reverse proxy in front of the core is to accept
([Behind a reverse proxy](deploy.md#behind-a-reverse-proxy)).

## What an import does

Customers, their sites, their requesters and their assets can be imported from CSV files, in
the UI (Customers, then Import from CSV files) by an agent who manages customers, or with
`hd import`; an assets file also needs managing the catalog, and without it the whole import is
refused. Each kind has its own file, in UTF-8 (Excel: "CSV UTF-8"), separated by commas or
semicolons, with a header row of the column names below in any order. The files of one import
are taken customers first, then sites, then requesters, then assets, so that a row can refer to
something an earlier file creates. Every import first shows what it would create, update and
leave out; nothing changes until it is applied (the Import button, or `--apply`), and applying
checks every row again.

A filled cell sets a value and an empty one leaves it; an import never deletes, retires or
offboards anything, never marks a requester departed, never brings an offboarded customer, a
retired site, a departed requester or a retired asset back, and never changes an asset an
add-on is the source of. A row that breaks a rule is left out with its reason, as are the
sites, requesters and assets whose customer row is left out, the requesters and assets whose
site row is left out, and the assets whose holder's row is left out; the other rows are
imported. The rows left out come back as a file with
the same columns and an `error` column giving the reason, ready to correct and import again (an
`error` column is ignored on import). A column without a name is ignored when all its cells are
empty, as in the columns spreadsheets write after the last one. A file with an unknown or
missing column, a file that is not UTF-8, or more than 5,000 rows in a file stops the whole
import before anything changes. In the UI, the files of one import travel in one JSON request
of at most 10 MiB, so their CSV text together must be somewhat smaller: quotes, line ends and
non-ASCII characters take more room once encoded as JSON.

## The files

Customers file. A customer is recognised by its
[external reference](../GLOSSARY.md#organizations-and-people), else by its name, ignoring case; a
row that could be two customers (two names that differ only in case, or a reference
naming one customer and a name naming another) is left out, and a customer is imported once
per file.

| Column | Meaning |
|---|---|
| `name` | The customer's name. The column is required; a new customer needs a value. |
| `external_system`, `external_name` | An external reference: a system, such as a monitoring tool, and the name it uses for the customer. Both or neither. It recognises the customer; one no customer has is added to the customer of the row. |
| `legal_name` | The legal name. |
| `tax_id`, `tax_country` | The tax identifier and its country (ISO 3166-1 alpha-2, such as `IT`); one always comes with the other. |
| `address` | The postal address; it can span several lines inside quotes. |
| `phone` | A phone number. |
| `website` | An `http` or `https` address; `https://` is added when there is none. |
| `notes` | Internal notes; a filled cell replaces the notes there. |

Sites file. It is taken after the customers file, so that a site can be at a customer that file
creates. A site is recognised by its name within its customer, ignoring case; a name that only a
retired site has is left out.

| Column | Meaning |
|---|---|
| `customer` | The site's customer, by name. |
| `customer_external_system`, `customer_external_name` | Or the customer by one of its external references. A sites file has the `customer` column, these two, or all three. |
| `name` | The site's name. Required. |
| `address` | The site's address. The column is required; a new site needs a value. |

Requesters file. A requester is recognised by any of their e-mail addresses, and is imported
once per file. A row is about one requester of its customer who has not departed, or about a
new one when none of its addresses belongs to anyone. It is left out when an address belongs to
a requester of another customer (departed or not), or to a requester who has departed, or when
its addresses belong to two requesters: an import moves, merges and brings back no one, and
takes no address from anyone. Those are done on the requester's page.

| Column | Meaning |
|---|---|
| `customer` | The requester's customer, by name. It must exist, or be created by the customers file, and not be offboarded. |
| `customer_external_system`, `customer_external_name` | Or the customer by one of its external references. A requesters file has the `customer` column, these two, or all three. |
| `email_addresses` | The requester's e-mail addresses, separated by commas, semicolons, spaces or line ends. Required. Those the requester does not have are added; none is taken away. |
| `name` | The requester's name. |
| `phone_numbers` | Phone numbers, separated by semicolons or line ends. Those the requester does not have are added; none is taken away. |
| `job_title` | The job title. |
| `site` | The requester's site, by name: one of their customer's sites, existing or created by the sites file, and not retired. |
| `notes` | Internal notes; a filled cell replaces the notes there. |

Assets file. An asset is recognised by its serial number within its customer, else by its name
within its customer, ignoring case, and is imported once per file. A row is about one asset
entered by hand and not retired, or about a new one when nothing matches. It is left out when it
matches an asset an add-on is the source of (even when it would change nothing: only the add-on
changes it), a retired asset (an active asset with its serial number or name comes first; a name
that only a retired asset has is not given to a new one), or two assets (two active ones with
its serial number, or, when its serial number matches none, two with its name); and when it is
recognised by its name while that asset has another serial number, since an import replaces no
serial number. Those are done on the asset's page.

| Column | Meaning |
|---|---|
| `customer` | The asset's customer, by name. It must exist, or be created by the customers file, and not be offboarded. |
| `customer_external_system`, `customer_external_name` | Or the customer by one of its external references. An assets file has the `customer` column, these two, or all three. |
| `name` | The asset's name. The column is required; a new asset needs a value. |
| `serial_number` | The serial number. It recognises the asset; one recognised by its name that has none gets it. |
| `kind` | The [asset kind](../GLOSSARY.md#what-tickets-refer-to), by name, ignoring case: one of the list the help desk manages (Administration, Asset kinds). The column is required; a new asset needs a value. |
| `site` | The asset's own site, by name: one of its customer's sites, existing or created by the sites file, and not retired. |
| `holder` | The requester the asset is given to, by one of their e-mail addresses: a requester of its customer, existing or created by the requesters file, who has not departed. |

## From the command line

From the command line, inside the core's pod, whose file system is read-only, a file is read
from standard input:

```sh
kubectl -n helpdesk exec -i deploy/hd-core -- hd import --customers - < customers.csv          # preview
kubectl -n helpdesk exec -i deploy/hd-core -- hd import --customers - --apply < customers.csv  # import
```

The command lists every row with what it does, or why it is left out. Inside the core's
container, of the pod or of Compose (`docker compose exec -T core hd import …`), only one file
comes in per command, from standard input, and no file of the rows left out can be written: the
listing gives each row left out and its reason, to correct in the file before importing it
again. Several files then go in one per command, in the order customers, sites, requesters,
assets, each previewed and applied before the next, so that a row can refer to what an earlier
file created. In the UI, the files go in one import, checked together before anything changes,
and the rows left out come back as files.

Run on a machine with
access to the database, `hd import --customers customers.csv --sites sites.csv --requesters
requesters.csv --assets assets.csv` takes the four files in one import and writes the rows left
out to `customers-left-out.csv`, `sites-left-out.csv`, `requesters-left-out.csv` and
`assets-left-out.csv` beside them (or into `--left-out DIR`); it refuses to write one over a
file it imports. `hd import --help` describes the columns too.
