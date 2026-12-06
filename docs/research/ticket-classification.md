# Ticket classification and requester self-service: how established systems do it

This research prepares the interview that will decide two things: how tickets are classified (in the
style of Category / Type / Item, such as `Account > Unlock` or `Software > Install`), and how
requesters open tickets themselves on a self-service portal by choosing that classification. It
reports how other systems do it and recommends nothing. The design is decided later.

**Sources.** Primary sources wherever they could be read; the exceptions carry a marker (below).
Each claim links to its source.

- **Open-source systems.** We read the source code at a pinned release, and the official
  documentation pinned by commit:
  - Zammad [`7.3.1`][z-tag] (2 December 2026), with its admin documentation at
    [`2df4adb`][zd-commit] (1 December 2026).
  - GLPI [`12.0.3`][g-tag] (2 December 2026), with its user documentation at [`f868e7f`][gd-commit].
    That repository is frozen at GLPI 11 and can lag behind the code.
  - osTicket [`v1.18.5`][o-tag] (2 December 2026), with its documentation at [`f2367c5`][od-commit]
    and its plugins at [`67a1450`][op-commit].
  - Request Tracker (RT) [`rt-6.0.4`][r-tag] (29 October 2026), with the `docs/*.pod` files of that tag.
- **Commercial systems.** We read the vendors' documentation pages in December 2026. Each one names
  the release it documents where the page says.
  - BMC's documentation was read on `docs.helixops.ai`, because `docs.bmc.com` refused automated
    reads. That site's ownership rests on its own footer ("BMC Helix and Helix refer to HelixOps,
    Inc.") and on a notice, seen only in a search excerpt, that Helix documentation moves there from
    `docs.bmc.com`. Every BMC claim below depends on it.
  - ServiceNow's pages document the Zurich, Australia and Brazil releases; the excerpts marked below
    come from older releases (Orlando, New York).

**Markers.**
- **(source only)**: a claim that rests on reading code that nobody ran here.
- **(excerpt only)**: the official page could not be read and its wording was seen only in a search
  engine's excerpt.
- **(community)**: a claim that rests only on the vendor's community forum.
- **(secondary)**: a claim that rests on a source that is neither the vendor nor the owner of the
  standard.
- **unconfirmed**: a claim that is not settled.

All example data is invented.

## Answers in brief

1. **CTI is a fixed classification in three levels, and its exact origin is unconfirmed.**
   - "Category / Type / Item" (CTI) is three dependent levels, each one narrowing the one above.
     HDI uses the abbreviation **(secondary)**.
   - The three names are, in BMC's products, the attributes that hold the three tiers of *product
     categorization* on a configuration item: `Category`, `Type` and `Item`. That an old Remedy help
     desk labelled its ticket fields that way is **unconfirmed**.
   - ITIL v3 describes the same idea without these names: "usually to three or four levels of
     granularity".
   - Systems differ in shape:
     - **Fixed tiers:** BMC (3 tiers), Freshservice and Freshdesk (3 levels), ServiceNow's
       category and subcategory (2 levels).
     - **Trees of any depth:** GLPI and osTicket.
     - **Trees with a cap:** Zendesk (up to 66 levels), Zammad tree selects (6 levels) and Zammad
       groups (10 levels).
     - **No category at all:** Zammad and RT classify with a container (group, queue) plus custom
       fields that admins create.
2. **Most systems classify twice, with a container that routes and a classification inside it.**
   - The *container* routes the ticket and often decides permissions: the group in Zammad, the
     queue in RT, the help topic and department in osTicket, the assignment group in ServiceNow,
     and the space in JSM.
   - The *classification* inside it is usually optional or required by configuration, and agents
     can change it.
   - What the classification drives, nearly everywhere: assignment when the ticket is created, the
     form fields shown, and reporting. Some systems also drive priority or SLA from it: osTicket
     directly, GLPI through rules.
   - A change after opening usually does **not** route the ticket again:
     - osTicket and GLPI derive assignment only at creation **(source only)**;
     - ServiceNow's assignment rules run only on unassigned records.
3. **Requesters usually choose from a separate, friendlier layer that maps onto the agents'
   classification.**
   - **Separate layer:**
     - JSM's *request types* map each onto exactly one agent-side work type.
     - ServiceNow's *record producers* fill incident fields from the requester's answers or from a
       template.
     - GLPI 12's *forms* set the ticket category from a fixed value or from an answer.
     - Zendesk's *ticket forms* sit next to agent-only fields; its own recipe is an agent-only
       "About" field, required to solve, for "internal categories that you would not want your end
       users to see".
   - **Same list, filtered:** osTicket (public or private topics), GLPI's `is_helpdeskvisible`
     flag, Zammad's list of groups requesters may create in, and RT's queues where the requester has
     `CreateTicket`.
   - **When the requester picked wrong, agents change it.** ITIL v3 and BMC keep a *separate*
     categorization made at closure or resolution, so that the original choice stays as it was.
4. **Some systems let each customer see its own options; others offer a workaround or nothing.**
   - **Native per-customer options:**
     - GLPI: categories belong to an entity, optionally recursive.
     - BMC: operational categories are related to companies, Global by default.
     - JSM: request types can be restricted to customer organizations, at most 50, and only for
       raising a request.
     - ServiceNow: catalog items are domain-separated data **(excerpt only)**, and user criteria
       decide who sees an item **(excerpt only)**.
   - **Only by workaround:**
     - Zendesk: a JavaScript recipe for the help-center theme, plus restriction per brand.
     - Freshservice for MSPs: the category tree is global; only "dynamic sections" vary per client.
     - Zammad: core workflows conditioned on the organization; this is our inference from the code.
   - **Not at all:** osTicket and RT (RT has no organizations).
5. **Requesters sign in in many ways, and an organization-wide view is a setting in most systems.**
   - **Sign-in in the open-source systems:**
     - All four offer a local password.
     - osTicket also lets a requester in with *ticket number + e-mail address*, sending an access
       link by e-mail by default, and through token links in its e-mails.
     - Zammad has many identity providers in core (SAML, OpenID Connect, Microsoft, Google and
       others) plus LDAP and a trusted-header SSO.
     - GLPI has LDAP, CAS, X.509 and an external method labelled "Other", but no OpenID Connect
       sign-in in core
       **(source only)**.
     - RT has LDAP or an external database through ExternalAuth, and a web-server `REMOTE_USER`.
     - osTicket's access link and the token links in its e-mails work as magic links. No such
       sign-in was found in Zammad, GLPI or RT.
     - Requesters created from e-mail have no password until they set one: through a reset e-mail
       in GLPI (sent at creation) and Zammad (on request), and only if enabled in RT, where it is
       off by default.
   - **What requesters see:** their own tickets by default.
   - **Organization-wide view:**
     - osTicket: per organization, "Primary contacts see all tickets" (the default for a new
       organization) or "All members see all tickets". This is the closest to our key requester.
     - Zammad: per organization, `shared`, on by default, lets members see *and update* each
       other's tickets.
     - Zendesk: per organization or per user.
     - JSM: requests are shared with the organization one by one.
     - GLPI: the "See tickets created by my groups" right, which the default Self-Service profile
       does not have.
     - RT: an optional "group tickets" section.
6. **Pitfalls stated in primary sources:**
   - ITIL v3 (read from a third-party reproduction of the book):
     - Start with a trial and an "other" category, then analyse it.
     - Review every one to three months, but keep the scheme stable for trending.
     - Details at logging "may be incomplete, misleading or incorrect", so check the category at
       closure in a separate field.
     - Users entering service requests as incidents through the web is a known error.
   - BMC: lists of up to ten values, mutually exclusive and complete; specify all three tiers.
   - GLPI: too many categories visible to end users make creating a ticket harder, and too few
     cannot qualify it.
   - JSM: name request types in the requesters' language ("Access to a system", not "VPN access").
   - Zendesk: 10 to 12 fields per form at most; agent-only categories.
   - Zammad: disable attributes rather than delete them; a type cannot change once applied; screen
     rules bind the UI only.
   - HDI **(secondary)**:
     - 10 to 15 top-level values.
     - Under 2 % of tickets in a path means it is too specific.
     - No lasting "other".
     - Avoid recategorizing during the ticket's life.
   - No vendor page read warns explicitly that requesters choose the wrong category. ITIL v3's
     note on service requests logged as incidents through the web interface is the nearest.

## 1. Category / Type / Item: what it is and where it comes from

**The term.** "Category / Type / Item" (CTI) names a fixed classification of three levels. Each
level is chosen from the values allowed under the level above it.

HDI, an association of support professionals, uses the abbreviation: "Analyze the "other"
categories on a weekly or bi-weekly basis to determine additional category/type/item (CTI)
structures" ([HDI][hdi-cti]). Its levels go from general to specific ([HDI][hdi-cti]):
- "The key is to keep the upper or primary level general but not too broad".
- "The second level should be specific but should not dive into the minutiae".
- "The third level provides much more granularity into the specifics of what is occurring in the
  incident".

HDI is **(secondary)**: it is an industry association, not a vendor of the systems below nor the
owner of ITIL.

**Where a vendor uses the three names.** In BMC's products the three names belong to the attributes
that hold the three tiers of *product categorization* on a configuration item, followed by
`ManufacturerName` and `Model` ([BMC Helix CMDB 26.1][bmc-cmdb-tiers]):

| Tier | Attribute | Example |
| --- | --- | --- |
| Tier 1 | `Category` | `Hardware` |
| Tier 2 | `Type` | `Processing Unit` |
| Tier 3 | `Item` | `Server` |

On the BMC page read, these names label the categorization of configuration items, which are
*things* like our assets. Whether BMC's ticket forms ever used them is the open question below.

It is often said that an earlier Remedy help desk application labelled its *ticket* fields Category,
Type and Item before BMC's ITSM suite renamed them *operational categorization tiers 1 to 3*. That is
**unconfirmed**: no BMC document found here says so, and only community material mentions it.

**ITIL.** ITIL v3 *Service Operation*, subsection "Incident Categorization" of §4.2.5, does not
use the words Category, Type and Item, but describes the same idea: "Multi-level categorization is
available in most tools - usually to three or four levels of granularity." Its figure 4.3 gives two
examples of four levels ([ITIL v3 SO, "Incident Categorization"][itil-v3]):
- `Hardware > Server > Memory Board > Card failure`
- `Software > Application > Finance suite > Purchase order system`

The ITIL text was read from a third-party reproduction of the book, not from a copy published by
AXELOS or PeopleCert, which sell it. The ITIL 4 *Incident Management* practice guide (2020) was not
read here, so what ITIL 4 says about categorization is **unconfirmed**.

**Fixed levels or a tree.** CTI in the strict sense has exactly three levels. BMC's categorizations
have three tiers, and a fourth operational tier exists only for another BMC product (section 2.2).
ITIL speaks of "three or four levels". Section 2 and the table in section 7 show which systems fix the
depth and which use a tree.

## 2. How the main systems model classification

### 2.1 ServiceNow (Zurich and Australia releases)

**Data shape.** An incident has two choice fields, **Category** and **Subcategory**. The base
system ships five categories, each with its subcategories ([Categorizing incidents][sn-cat]):

| Category | Subcategories |
| --- | --- |
| Inquiry / Help | Antivirus, Email, Internal Application |
| Software | Email, Operating System |
| Hardware | CPU, Disk, Keyboard, Memory, Monitor, Mouse |
| Network | DHCP, DNS, IP Address, VPN, Wireless |
| Database | DB2, MS SQL Server, Oracle |

The form says: "After selecting the category, select the subcategory, if applicable"
([Create an incident][sn-create]).

Subcategory depends on Category through the "dependent value" of each choice. The official pages
read here do not describe this mechanism, so it rests on **(community)** answers only
([community][sn-dependent]).

**Who defines it.** Administrators: "An administrator can add additional categories and
subcategories, and use them in assignment rules and notifications" ([Categorizing
incidents][sn-cat]). They edit them with "Configure Choices" ([Configure category][sn-configure]).

**Required.** The official pages read here give no mandatory note.

**What it drives.**
- **Routing.** "Categorization of incidents helps in routing to the right team" ([Categorizing
  incidents][sn-cat]).
  - Assignment rules "automatically assign a task to a user or group based on pre-defined
    conditions" and "are designed to run at the time you open a record" ([Assignment
    rules][sn-assign-rules]).
  - "The task record must be unassigned", and "Assignment rules cannot overwrite existing
    assignments" ([Assignment rules module][sn-assign-module]). So a category changed later does not
    route the ticket again through these rules.
  - "Data lookup rules offer a generic way to change any field value" ([Assignment
    rules][sn-assign-rules]). An example that assigns an incident by category `Request` and
    subcategory `Password Reset` is **(excerpt only)** ([example][sn-lookup-example]).
- **Priority** does not come from the category: "Priority is based on impact and urgency" ([Create
  an incident][sn-create]).
- **Reporting.** "You can also generate reports based on category and subcategory of incidents"
  ([Configure category][sn-configure]).

**Change after opening.** The pages read do not say. The assignment rules above do not run again
on a record that is already assigned.

**Requester side.** Requesters open incidents from the service catalog. A *record producer* is "a specific
type of catalog item that allows end users to create task-based records … such as incident records,
from the service catalog" ([Record producer][sn-rp]). It sets incident fields in two ways
([Populate record producer data][sn-rp-populate]):
- A variable named like a field fills it: "Create a variable on the record producer with the same
  name as the field in the target record".
- A template fixes a value: "Define a template to assign a static field value for all records
  created by the record producer".

So a requester's answer, or the choice of the record producer itself, sets the agent-side category.

**Per customer.** Incidents support *domain separation*, and "An ITIL user belonging to a parent
domain can see incidents of all its child domains" ([Domain separation][sn-domain]). That page says
nothing about categories.
- Catalog items, record producers included, "are domain-separated as data" **(excerpt only)**
  ([Service Catalog domain separation][sn-domain-catalog]).
- Who may see an item is set by user criteria in "Available For" and "Not Available For"
  **(excerpt only)** ([User criteria][sn-user-criteria]).
- Choice lists that differ per domain are **(community)** only.

**Unconfirmed.** That a resolution code is required when resolving rests on **(community)** answers
only.

### 2.2 BMC Helix ITSM (formerly Remedy)

**Data shape.** There are four kinds of categorization: operational, product, resolution and
resolution product. "Each category type supports up to three hierarchical tiers"
([Categorization, ITSM 26.3][bmc-cat]).
- *Operational* categorization answers "What work needs to be performed?" ([Categorization, ITSM
  26.3][bmc-cat]).
- *Product* categorization adds a product name and a manufacturer to its three tiers. "Version can
  be specified on CIs but is not part of the Product Catalog" ([CMDB 26.1][bmc-cmdb-tiers]).
- A fourth operational tier exists only for BMC Helix Business Workflows: "You cannot use operational
  category tier 4 for BMC Helix ITSM applications" ([Configuring operational
  catalogs, ITSM 25.1][bmc-opcat-company]).

**Who defines it.** Administrators, as foundation data. "Operational categories must be related to
a company before they are available on BMC Helix ITSM forms" ([Configuring operational
catalogs][bmc-opcat-company]).

**Per customer.** Companies are BMC's tenants, so categories can differ per customer
([Configuring operational catalogs][bmc-opcat-company]):
- "When you save the operational category, it is automatically related to the Global company", so
  every company sees it.
- "Delete the -Global- entry to make the operational category specific to certain companies".
- Each category is also enabled per application and module.

**Required.** **unconfirmed**: the pages read do not say whether operational or product
categorization is mandatory.

**When it is set, and change after opening.**
- When operational and product categorization are set is not stated on the pages read.
- "When an incident is moved to the **Resolved** status, you can optionally specify its Resolution
  category" ([Categorization, ITSM 26.3][bmc-cat]). A Service Desk page that makes the resolution
  category mandatory before closing is **(excerpt only)**.
- That templates preset the categories and agents can change them afterwards is **(excerpt only)**.

**What it drives.**
- **Assignment.** "You can map the Assignment entry using the following data structures:"
  Organization, Location, Operational Categorization and Product Categorization ([Configuring
  assignments, ITSM 26.1][bmc-assign]).
  - "When two or more assignment rules match the criteria, the one that has a greater sort order is
    given preference".
  - "A default assignment configuration rule must be available for each company".
- **Routing and reporting** are both listed as benefits ([Categorization, ITSM 26.3][bmc-cat]).
- Whether service-level targets can be conditioned on categorization is **unconfirmed**.

**Requester side.** How requesters choose in BMC's self-service product (Digital Workplace) was not
researched, so it is **unconfirmed**.

### 2.3 Jira Service Management Cloud

**Data shape.** There are two layers, both defined by the space's administrators:
- **Request types**, for requesters: "Request types are the types of requests that your customers
  can create" ([What are request types][jsm-rt]).
- **Work types** (formerly issue types), for agents: "Every request type in Jira Service Management
  is connected to a work type." "One work type can be used for many different request types", but
  "one request type can only be connected to one work type at a time" ([Request types vs work
  types][jsm-rt-vs-wt]).

Request types manage "naming, portal customization, and work categories"; work types manage
"workflows and fields" ([same page][jsm-rt-vs-wt]).

A request type has a name, a description, an icon, a portal group and a work type, and it decides
"what fields will be displayed to both your customers and your agents" ([Create a request
type][jsm-rt-create]).

Each request type is a flat entry, not a tree.
- *Portal groups* only arrange request types on the portal: "You can add a request type to more
  than one group" ([Portal groups][jsm-portal-groups]).
- "To hide a request type from your portal, remove it from all portal groups"; hidden request types
  "will still show up in search" ([Portal groups][jsm-portal-groups]).

**Per customer.** "You can restrict request types by users, groups, customer accounts and customer
organizations" ([Restrictions][jsm-restrict]). Limits of a restriction ([same page][jsm-restrict]):
- At most 50 entries may be given access ("No more then 50 users, groups, or organizations").
- It affects only the choice: "These restrictions only apply to raising a request, and don't extend
  to viewing a work items once it's created".
- It is not enforced on every channel: restricted request types can be used "including APIs except
  in email, chat, widget, and the virtual agent".

**Change after opening.** A Data Center article shows agents setting the request type on a request
created outside the portal, by hand or with the automation action "Edit Request Type" ([No
match][jsm-nomatch]). The Cloud equivalent is **unconfirmed**.

**What it drives.** The work type's workflow and fields, and the portal form. Whether SLAs and queues
can be conditioned on request type is **unconfirmed** in the pages read.

**Guidance** ([Help customers find the right request type][jsm-find]):
- "Name request types with language familiar to your customers", for example "_Access to a system_
  instead of _VPN access_".
- "Use examples in your request type descriptions".

Atlassian also advises: "Break request types down into smaller chunks, such as Get help with printers
or Get wi-fi access" ([How request types are used][jsm-rt-used]).

### 2.4 Zendesk

**Data shape.**
- **Ticket forms.** "A ticket form is a set of predefined ticket fields for a specific support
  request" ([Ticket forms][zd-forms]).
- **Custom fields** on the forms: drop-down, multi-select and others ([Custom fields][zd-fields]).
- **Nested drop-down values.** A drop-down's values nest with a double colon: "The values of your
  custom field options contain the categories and selection value separated by double colons (::)".
  Nesting allows "multiple levels of organization (up to 66)" and "up to 2,000 values" per list
  ([Organizing drop-down options][zd-nested]). An invented example: `Account::Unlock`.
- **Tags.** "Drop-down list, multi-select, and checkbox custom fields generate tags"
  ([Custom fields][zd-fields]).

**Who defines it.** Administrators.

**Required.** Each field has two separate requirements ([Custom fields][zd-fields]):
- "Required to submit a request", for the requester.
- "Required to solve a ticket", for the agent.

**Visibility of a field** is one of ([Custom fields][zd-fields]):
- "Only agents can view and edit the field."
- "Agents and end users can view and edit the field."
- "End users can only view the field."

**Requester side.** "Forms can be visible to end users and agents or to agents only"; "If multiple
forms are visible to end users, then end users choose the appropriate form to submit their request"
([Ticket forms][zd-forms]). Conditional fields show a field only when another has a given value,
separately for agents and requesters, and "Conditional ticket field logic applies only to the ticket
submission form" ([Conditional fields][zd-conditional]).

Zendesk's own recipe for agent-side classification is an agent-only drop-down, the "About" field
([The About field][zd-about]). It is a "custom drop-down ticket field that agents can use to
categorize tickets", made required "so that agents have to fill it out before setting a ticket to
solved". Zendesk explains that it "contains internal categories that you would not want your end
users to see" ([Form design][zd-design]).

**Change after opening.** "Agents can apply any available form to a ticket or change a ticket's
existing form" ([Applying forms][zd-apply]).

**Per customer.**
- Forms can be limited to brands: "deselect Apply to all brands" ([Ticket forms][zd-forms]).
- Per organization, the documented way is a JavaScript recipe for the help-center theme. It "doesn't
  work for unauthenticated users or users who don't have an organization. For these users, all forms
  display", and "Zendesk doesn't support or guarantee the code" ([Hide forms by
  organization][zd-forms-org]).

**What it drives.** The fields shown, and triggers and reports through the field's tags. An official
page showing a trigger that routes on a field's value was not read, so that is **unconfirmed**.

### 2.5 Freshservice and Freshdesk

**Data shape.**
- Freshservice's **Category** is "A 3-tiered dependent field to help categorize tickets" ([Field
  types][fs-types]), labelled Category > Sub category > Item ([Customizing ticket
  fields][fs-customize]).
- "Dependent fields allow you to nest each item into 3 levels of categories" ([Dependent
  fields][fs-dependent]).
- "Default fields, such as the Category field cannot be deleted" ([Customizing ticket
  fields][fs-customize]).
- Freshdesk's dependent field likewise has a "3-level hierarchy: Category > Subcategory > Item"
  ([Freshdesk ticket fields][fd-fields]).

**Who defines it.** Administrators, in the ticket field settings ([Customizing ticket
fields][fs-customize]).

**Required.** The behaviour is set separately for agents and requesters ([Incident
categories][fs-incident-cat]): "When agents create a new ticket, they will be prompted to select an
incident category". Whether it can be made mandatory for requesters in Freshservice is
**unconfirmed**.

**Change after opening.** **unconfirmed** on the pages read.

**Requester side.**
- Freshservice: "You can choose visibility, editing permissions, and other field behavior for Agents
  and Customers" ([Dependent fields][fs-dependent]). The incident category's behaviour is set "for
  agents and requesters" ([Incident categories][fs-incident-cat]), but the exact option names are
  **unconfirmed**.
- Freshdesk: "When a customer picks a category, the relevant subcategory dropdown appears", and a
  field can be made mandatory on submission ([Freshdesk ticket fields][fd-fields]).

**What it drives.** The Workflow Automator routes by category. The documented example is "Select the
parameter if Category is and choose the value Hardware" with the action "Assign to group … Hardware
Team" ([Workflow scenarios][fs-workflow]).

**Per customer.** In Freshservice for managed service providers, dependent fields are configured "at
the global level", while "dynamic sections for custom dropdown fields" can be set "at the
client-specific level" ([MSP ticket form fields][fs-msp]). So the category tree is shared by all
clients.

### 2.6 Zammad 7.3.1

**Data shape.** Zammad has no category field of its own. Its documentation says so: "Because there is
no built in category field in Zammad, you first have to create a custom ticket attribute … The field
type must be one of the select types" ([docs][z-doc-nocat]).

What it has instead:
- **Group.** Every ticket has one (`group_id`, `null: false`, data type `tree_select`)
  ([source][z-attr-group]).
  - Groups nest up to 10 levels (`def self.max_depth; 10`) ([source][z-group-depth]).
  - Agents' permissions are given on groups too: "Each ticket can only belong to one group, and you
    can decide via **group permissions** … what access your agents have" ([docs][z-doc-groups]).
    The ticket scope for agents is `tickets.group_id IN (?)` ([source][z-scope-agent]).
  - So the group classifies the ticket and authorizes agents at once.
- **Type.** A select seeded with Incident, Problem and Request for Change, but `active: false` by
  default ([source][z-attr-type]).
- **Tags.** Only agents set them ([source][z-attr-tags]): "All agents can tag tickets"
  ([docs][z-doc-tags]).
- **Custom attributes** from the Object Manager, among them `select`, `multiselect`, `tree_select`
  and `multi_tree_select` ([source][z-attr-types]).
  - A tree select "supports up to 6 hierarchy levels" ([docs][z-doc-types]). Only the admin UI
    enforces that limit; the server's validator does not ([UI][z-ui-depth],
    [validator][z-validator]) **(source only)**.
  - "You cannot change the attribute format / type as soon as it is applied"
    ([docs][z-doc-types-change]).

**Who defines it.** Administrators, in the Object Manager and the group settings.

**Required.** Only the group. Any attribute can be made required per screen and per role (agent, or
"customer", Zammad's name for a requester), but "these settings aren't affecting data creation via other channels than the UI"
([docs][z-doc-perm]).

**Change after opening.** Agents change whatever the edit screen allows. A requester's update is cut
down to the title, the state and every active attribute that is not internal
([source][z-ctl-customer-update]). So a requester never changes the group, but can change a
non-internal custom attribute through the API **(source only)**.

**What it drives.**
- **Core workflows** make fields depend on each other ([docs][z-doc-cw]):
  - They can show and hide fields, set them mandatory, add or remove an option, set a fixed value,
    and more.
  - Their conditions can read the signed-in user and follow the ticket's requester (Zammad's "customer"), organization and
    group ([source][z-cw-condition]). The documentation's example fixes a "Category" attribute per
    group ([docs][z-doc-cw-example]).
  - Restricted values are checked on the server when a ticket is created or updated through the
    UI's screens ([source][z-cw-validate]).
  - But "API calls are only partly affected" ([docs][z-doc-cw-limits]), and workflows run "for
    **all roles**. This also affects your customers!" ([docs][z-doc-cw-roles]).
- **Triggers** set group, owner and priority from conditions ([docs][z-doc-trigger]). Whether a
  trigger can set a custom attribute is **unconfirmed**.
- **Overviews** can group tickets by an attribute ([docs][z-doc-overviews]).

### 2.7 GLPI 12.0.3

**Data shape.** *ITIL categories* (`glpi_itilcategories`) form a tree: each has a parent
(`itilcategories_id`), a full path (`completename`) and a `level` ([schema][g-sql-cat]). The class is
a `CommonTreeDropdown` ([source][g-cat-class]).

A category also carries ([schema][g-sql-cat], [labels][g-cat-labels]):
- a unique `code`;
- a technician and a group in charge;
- a knowledge base article;
- flags saying which kinds of record it is offered for (`is_incident`, `is_request`, `is_problem`,
  `is_change`);
- the flag `is_helpdeskvisible`, "Visible in the simplified interface";
- one template per kind of record.

Next to the category, a ticket has a *Type*, Incident or Request ([source][g-ticket-type]). The
category list is filtered by it ([source][g-ajax-cat-type]).

**Per customer.** Each category belongs to an *entity*, and can be made recursive to the entity's
children (`entities_id`, `is_recursive`).
- A ticket is offered only the categories of the active entities ([source][g-ajax-cat]).
- A ticket refuses a category of another entity that is not recursive to it
  ([source][g-cat-valid]).

GLPI separates customers by entity, so **each customer can have its own categories**.

**Who defines it.** Administrators, per entity.

**Required.** Not by default: the default ticket template makes only the description mandatory
([source][g-default-template]). A template can make the category mandatory
([source][g-template-fields]).

**Change after opening.** Agents with the right to update tickets change it at any time. A requester
can change it only while the ticket is neither solved nor closed and has no follow-up and no task yet
([source][g-requester-update]). Business rules run again on update ([source][g-rules-update]).

**What it drives.**
- **Form.** The category's template is chosen before the profile's and the entity's
  ([source][g-template-choice]). Templates make fields mandatory, hidden, predefined or read-only.
- **Assignment.** On creation, depending on the entity setting `auto_assign_mode`, the category's
  technician and group become the ticket's assignees ([source][g-autoassign],
  [modes][g-autoassign-modes]). No such step runs on update **(source only)**.
- **Rules and SLA.** Business rules match on the category and its code, and can set the category
  ([source][g-rule-criteria]). Rule actions can set the SLAs ([source][g-rule-sla]). The category
  has no SLA of its own.
- **Reporting.** Statistics group by category ([source][g-stat]).

**Requester side: the service catalog.** In 12.0.3 a requester in the simplified interface who
opens a new ticket is sent to the *service catalog* ([source][g-redirect]), made of *forms*.
- Forms have their own category tree, "Service catalog category", which is global (no entity)
  ([source][g-form-cat], [schema][g-sql-form-cat]).
- The forms themselves belong to entities, and an allow list of users, groups and profiles says who
  may use each one ([schema][g-sql-form], [source][g-form-access]).
- A form sets the ticket's ITIL category in one of three ways ([source][g-form-strategy],
  [default][g-form-strategy-default]):
  - a fixed value;
  - the answer to a given question;
  - the last valid answer, which is the default.
- A category question shows only categories visible in the simplified interface
  ([source][g-form-question]).
- A new installation ships the forms "Report an issue", which asks for a category and creates an
  incident, and "Request a service" ([source][g-default-forms]).

The version that introduced forms was not checked.

### 2.8 osTicket v1.18.5

**Data shape.** *Help topics* (`help_topic`) nest through `topic_pid` ([schema][o-sql-topic]). The
depth is not limited: the parent can be any other topic, and names are shown as "Parent / Child"
along the whole chain ([parent select][o-topic-parent], [names][o-topic-names]).
- A topic is public or private (`ispublic`), and active, disabled or archived
  ([flags][o-topic-flags]).
- A ticket has one `topic_id` ([schema][o-sql-ticket-topic]).
- Nothing ties topics to an organization **(source only)**: the portal always lists all public
  topics ([source][o-client-open]).

**Who defines it.** Administrators.

**Required.**
- **Web portal:** a topic is required when a requester opens a ticket, and it must be a public one
  ([source][o-required], [public check][o-public-check]).
- **Agents:** a topic is also required when an agent opens a ticket.
- **E-mail:** not required. The ticket takes the mailbox's topic, then the default topic, which may
  be none ([source][o-email-topic]).
- **Closing:** an optional setting, "Require Help Topic to Close", is off by default
  ([config][o-config-close], [check][o-close-check]).

**Change after opening.** Agents with the edit permission change it, and the change is logged
([source][o-topic-edit]). After the change only a *transient* SLA is chosen again
([source][o-sla-reselect]). Department, assignee and priority are not derived again **(source
only)**.

**What it drives.**
- **At creation**, the topic sets the department, status, priority, assignment to an agent or a
  team, the SLA, and whether an automatic reply is sent ([source][o-create-topic]).
- It can give tickets their own **number format** ([source][o-number]).
- It adds the **custom forms** linked to it, which ask the requester for more fields
  ([schema][o-sql-topic-form], [source][o-topic-forms]).
- **Ticket filters** can match on the topic and set it, at creation only ([match][o-filter-match],
  [action][o-filter-action], [create][o-filter-create]).

The documentation notes: "When Users select the Help Topic, they are not aware of the configurations
in place for that Help Topic" ([docs][o-doc-topic]).

### 2.9 Request Tracker 6.0.4

**Data shape.**
- **Queues.** A ticket is always in one queue: "A container that groups related tickets, like a
  shared inbox … a queue can be organized around anything: a product, a project, a stage of work"
  ([glossary][r-glossary]).
- **Custom fields** give finer classification. They are global or attached to queues
  ([schema][r-schema-cf], [source][r-queue-cfs]).
- **Cascading selects.** A child field is "based on" a parent field, and each value of the child
  carries, in its `Category` column, the parent value it belongs under ([schema][r-schema-cfv],
  [admin][r-cf-basedon]).
  - The narrowing happens in the browser ([source][r-cascade-js]).
  - No server-side check that a child value fits the parent was found **(source only)**.
- **No organizations.** `Users.Organization` is free text and controls no access
  ([schema][r-schema-org]).

**Who defines it.** Administrators: the queues, and the custom fields attached to each queue (the
right `AssignCustomFields`, [source][r-cf-assign]).

**Required.** The queue is always required. A custom field is mandatory only through a validation
pattern, the default choice being `(?#Mandatory).` ([config][r-cf-patterns]). The web forms check
it, SelfService included ([source][r-validate-cf]). Whether it holds for tickets created by e-mail
is **unconfirmed**.

**Change after opening.**
- Moving a ticket needs `ModifyTicket` on it and `CreateTicket` in the target queue. The owner falls
  back to Nobody when they cannot own tickets there ([source][r-setqueue]).
- Changing a custom field's value needs `ModifyCustomField`, or `SetInitialCustomField` at creation
  only ([source][r-cf-rights]).
- "Moving a ticket to a different queue may change the available statuses, custom fields, and staff
  who can access it" ([docs][r-doc-queue-move]).

**What it drives.** The queue decides rights, lifecycle, the custom fields offered and the scrips
that run. The built-in scrip condition "On Queue Change" reacts to a move
([source][r-scrip-queuechange]).

## 3. Requester-facing and agent-facing classification

**Two kinds of design.** Systems either show requesters a separate layer that maps onto the agents'
classification, or show them the same list, filtered.

| System | What the requester chooses | How it maps to the agents' side |
| --- | --- | --- |
| JSM | A request type, in a portal group | Each request type is bound to one work type; many request types can share a work type ([source][jsm-rt-vs-wt]) |
| ServiceNow | A catalog item or record producer | Variables named like incident fields fill them, or a template sets fixed values ([source][sn-rp-populate]) |
| GLPI 12 | A form in the service catalog | The form sets the ITIL category from a fixed value or an answer ([source][g-form-strategy]) |
| Zendesk | A ticket form, and the fields it shows | Agent-only fields (the "About" recipe) hold the internal categories ([source][zd-design]) |
| osTicket | A public help topic | Same topics; private ones are for agents only ([source][o-topic-public-tip]) |
| GLPI (category) | An ITIL category marked visible in the simplified interface | Same tree, filtered ([source][g-ajax-cat]) |
| Zammad | A group from those allowed to requesters, and attributes shown to them | Same group; the default is all groups ([source][z-create-groups], [docs][z-doc-web-groups]) |
| RT | A queue where the requester has `CreateTicket` | Same queues ([source][r-selfservice-queues]) |
| Freshservice and Freshdesk | The Category field, if shown to requesters | Same field ([source][fs-dependent]) |

**When the requester picked wrong.**
- **Agents change the classification:**
  - Zendesk: "Agents can apply any available form to a ticket or change a ticket's existing form"
    ([source][zd-apply]).
  - osTicket: the help topic is edited and the edit is logged ([source][o-topic-edit]).
  - GLPI: the ITIL category is updated ([source][g-requester-update]).
  - RT: the ticket moves to another queue, subject to rights ([source][r-setqueue]).
  - JSM: "Edit Request Type", as an automation action or a field, in a Data Center article
    ([source][jsm-nomatch]).
- **Little follows a change:**
  - In osTicket and GLPI, assignment is not derived again **(source only)**.
  - ServiceNow's assignment rules skip records that are already assigned ([source][sn-assign-module]).
  - In osTicket only a transient SLA is chosen again ([source][o-sla-reselect]).
- **Some keep the first choice and add a second one:**
  - ITIL v3 asks that categorization be "checked, and updated if necessary, at call closure time (in
    a separate closure categorization field, so as not to corrupt the original categorization)"
    ([ITIL v3 SO, "Incident Categorization"][itil-v3]).
  - BMC has a separate resolution categorization set at resolution ([source][bmc-cat]).
  - Zendesk's "About" field is required only to solve ([source][zd-about]).

## 4. Classification per customer

| System | How a customer sees its own options | Source |
| --- | --- | --- |
| GLPI | Categories belong to an entity (optionally recursive to its children); forms belong to entities and have allow lists | [schema][g-sql-cat], [check][g-cat-valid], [forms][g-sql-form] |
| BMC Helix ITSM | Operational categories are related to companies; Global by default, company-specific when the -Global- entry is deleted | [source][bmc-opcat-company] |
| JSM | A request type can be restricted to customer organizations (at most 50 entries), for raising a request only, and not by e-mail or chat | [source][jsm-restrict] |
| ServiceNow | Domain separation; catalog items are separated per domain and user criteria decide who sees an item **(excerpt only)**; choice lists per domain **(community)** | [domain][sn-domain], [catalog][sn-domain-catalog], [criteria][sn-user-criteria] |
| Zendesk | No setting found; a theme JavaScript recipe hides forms per organization; forms can be limited per brand | [recipe][zd-forms-org], [forms][zd-forms] |
| Freshservice (MSP) | Dependent fields are global; only dynamic sections vary per client | [source][fs-msp] |
| Zammad | No setting; core workflows can condition options on the organization (our inference) | [source][z-cw-condition] |
| osTicket | None; filters can change the topic after submission based on organization data | [source][o-client-open], [filter][o-org-filter] |
| RT | None; RT has no organization | [schema][r-schema-org] |

## 5. Self-service portal access for requesters

### 5.1 How requesters sign in (open-source systems)

**Zammad.**
- **Password, sign-up and reset.** Password login, self sign-up (`user_create_account`, "Enables
  users to create their own account via web interface") and password reset are seeded on
  ([source][z-settings-login]).
- **Accounts from e-mail.** A requester who writes in gets an account automatically: "Deactivation of
  above function does not deactivate automatic account creation!" ([docs][z-doc-autocreate]).
- **First password.** Such a requester can set a first password through the reset, which requires
  only an e-mail address and an active user ([source][z-pw-reset]) **(source only)**.
- **Identity providers in core.** Seeded settings cover Twitter, Facebook, Google, LinkedIn, GitHub,
  GitLab, Microsoft 365, Weibo, SAML and OpenID Connect ([source][z-settings-auth]), plus LDAP and a
  trusted-header single sign-on ([source][z-sso]).
- **Magic links.** No passwordless sign-in for requesters was found. The only one-time login link is
  the administrators' fallback ([docs][z-doc-onetime]).

**GLPI.**
- **Self-Service profile.** Requesters use the default *Self-Service* profile, which opens the
  simplified interface ([source][g-selfservice-profile]).
- **Sign-in methods.** GLPI's own database, a mail server (IMAP), LDAP, an external method labelled
  "Other", CAS,
  X.509, API tokens and a cookie ([source][g-auth-methods]). Its OAuth constant is only a placeholder
  for the API, and no OpenID Connect sign-in for users exists in core **(source only)**.
- **Accounts from e-mail.** The mail collector can create users from e-mail ("Automatically create
  user from email"). They get a random password and a password-reset e-mail ([source][g-mail-user],
  [reset][g-mail-user-reset]).

**osTicket.**
- **Ticket number and e-mail address** ("Check Ticket Status") ([source][o-accesslink]).
  - With "Require email verification" on, which is the default, an access link is sent by e-mail;
    otherwise access is immediate ([source][o-login-accesslink]).
  - The help text warns that turning verification off "might allow third-parties (e.g. ticket
    collaborators) to impersonate the ticket owner" ([source][o-verify-tip]).
  - Such a guest sees only that one ticket ([source][o-guest]).
- **Token links** in e-mails ([source][o-authtoken]).
- **Registered accounts with a password** ([source][o-client-auth]). Registration is "disabled" (all
  requesters are guests), "public" or "closed" (only agents register requesters), the default
  ([settings][o-registration], [defaults][o-registration-defaults]).
- **LDAP, OAuth2 and CAS** come only from plugins ([LDAP][op-ldap], [OAuth2][op-oauth2]).

**RT.**
- **Who gets SelfService.** "The Self Service Interface is a view automatically presented to
  Unprivileged users who have a password and log into the web UI" ([source][r-selfservice-config]).
- **Requesters from e-mail** are created without a password ([source][r-autocreate]).
- **Password reset** is off by default ([source][r-reset]). Otherwise administrators set passwords.
- **Single sign-on** comes from the web server's `REMOTE_USER` ([source][r-remoteuser]).
- **LDAP, an external database or an SSO cookie** come through ExternalAuth ([docs][r-externalauth]).
- No native SAML or OpenID Connect was found.

### 5.2 How requesters sign in (commercial systems)

- **JSM:** password, or single sign-on through an identity provider with Atlassian Guard
  ([source][jsm-auth]). A portal can be open or restricted to requesters invited by an agent
  ([source][jsm-perms]).
- **Zendesk:** Zendesk's own accounts; Facebook, Google and Microsoft; JWT or SAML single sign-on. The
  help center is open, closed or restricted ([source][zd-signin]). Anonymous submissions "create a
  suspended ticket and send a verification email" ([source][zd-anonymous]).
- **Freshservice:** a login policy per portal, with "SSO, Google Sign-In, or username and password"
  ([source][fs-portals]). Passwordless login is **unconfirmed**.
- No magic-link sign-in for requesters was found in the official pages of any of these.

### 5.3 What requesters see

| System | By default | Wider view |
| --- | --- | --- |
| osTicket | Own tickets, and tickets they are a collaborator on | Per organization: "Primary contacts see all tickets" (the default for a new organization) or "All members see all tickets" ([flags][o-org-flags], [default][o-org-default], [UI][o-org-ui], [rule][o-org-rule], [listing][o-client-list]) |
| Zammad | Own tickets | An organization marked `shared`, true by default, lets all its members (primary or secondary organization) see *and update* each other's tickets ([scope][z-scope-customer], [ticket][z-policy-shared], [default][z-attr-shared]); the docs warn "This can cause serious issues" ([docs][z-doc-shared]) |
| Zendesk | Per organization: "Can view own tickets only" | "Can view all organization tickets" (with or without comments), per organization, or "Can view tickets from user's organization", per user; "the more permissive one overrides" ([source][zd-org-access]) |
| JSM | Own requests | A request is shared with an organization the requester belongs to, if "Sharing requests with organization" is enabled ([source][jsm-perms], [share][jsm-share]) |
| GLPI | Own tickets, and tickets they observe or wrote (Self-Service profile) | The right "See tickets created by my groups" (tickets with one of their groups as requester or observer), not in the default profile ([rule][g-canview], [label][g-readgroup], [profile][g-selfservice-rights]) |
| RT | Tickets where they are Requestor | A "group tickets" section, off by default (`$SelfServiceShowGroupTickets`) and behind the right `SeeSelfServiceGroupTicket` ([source][r-group-tickets], [config][r-group-tickets-config]) |
| Freshservice | Own tickets | Ticket sharing within a team, and a department view enabled per user ([source][fs-sharing]) |

osTicket's *primary contact* is a person marked per organization who can be given all of its
tickets. It is the closest of these to our *key requester*; the sources read describe only what it
can see.

## 6. Known pitfalls in primary sources

- **ITIL v3, *Service Operation* §4.2.5, subsections "Incident Categorization" and "Incident
  Closure"**, read from a third-party reproduction ([source][itil-v3]):
  - Start with "'best guess' top-level categories - and include an 'other' category", run a trial
    "long enough for several hundred incidents to fall into each category", and analyse the "other"
    category to find missing ones.
  - "Review and repeat these activities after a further period - of, say, one to three months".
  - "Be aware that any significant changes to categorization may cause some difficulties for incident
    trending or management reporting - so they should be stabilized unless changes are genuinely
    required."
  - "Sometimes the details available at the time an incident is logged may be incomplete, misleading
    or incorrect", so the category is checked at closure in a separate field. At closure, agents
    "Check and confirm that the initial incident categorization was correct".
  - Service requests "are sometimes incorrectly logged as incidents (e.g. a user incorrectly enters
    the request as an incident from the web interface)". This is the one statement found about
    requesters choosing wrong.
- **BMC Helix ITSM: Service Desk 25.3** ([source][bmc-planning]):
  - "Lists of up to ten values are considered manageable."
  - "All values should be mutually exclusive." "Ambiguous values cause unreliable results in
    searches and reporting."
  - "Each list of values should be complete."
  - "Specify all three tiers."
- **GLPI** ([docs][gd-cat-advice]):
  - "a too large number visible by end-users will make ticket creation less easy, whereas a too small
    number will not allow you to correctly qualify the demand"
  - "A category can be invisible in simplified interface, in order to reduce list of categories for
    end-users."
- **Atlassian:** "Name request types with language familiar to your customers" ([source][jsm-find]).
  That too many request types make the right one hard to find, and the advice to group request types
  "Once you have seven or more", are **(excerpt only)**.
- **Zendesk** ([source][zd-design]):
  - "We recommend that you include no more than 10 to 12 fields in total."
  - Agent-only categories, so that requesters do not see internal ones.
- **Zammad:**
  - "Try to avoid deleting attributes (and disable them instead)" ([docs][z-doc-objects]).
  - An attribute's type cannot change once applied ([docs][z-doc-types-change]).
  - Screen permissions bind only the UI ([docs][z-doc-perm]).
- **RT:**
  - Moving a ticket to a queue with another lifecycle fails without a mapping ([docs][r-doc-lifecycle]).
  - A move "may change the available statuses, custom fields, and staff who can access it"
    ([docs][r-doc-queue-move]).
- **HDI (secondary)** ([source][hdi-cti]):
  - "Ten to fifteen high-level choices should keep the level of detail at the correct level."
  - "If a CTI structure contains less than 2%, then it probably is too specific."
  - "Long-term use of the other structure should be avoided."
  - "Changes to the categorization of an incident throughout the incident management process should
    be avoided"; instead, "create a closure categorization".
- **Not found in the vendor pages read:**
  - a warning about overusing "Other";
  - a warning that requesters choose the wrong category;
  - advice to recategorize at closure.

  Only ITIL, HDI and third-party blogs say these things, and the blogs are not cited here.

## 7. Comparison table

| System | Name | Shape | Per customer | Required | Agents change it after opening | Drives | Requester chooses |
| --- | --- | --- | --- | --- | --- | --- | --- |
| ServiceNow | Category, Subcategory | 2 fixed levels, dependent choices **(community)** | Domain separation; catalog per domain **(excerpt only)** | Not stated | Not stated; assignment rules only when unassigned | Assignment rules, notifications, reports | Record producer, which fills the fields |
| BMC Helix ITSM | Operational, product, resolution categorization | 3 fixed tiers each | Per company, Global by default | **unconfirmed** | **(excerpt only)**; resolution category at resolution | Assignment, routing, reporting | **unconfirmed** |
| JSM | Request type (requester), work type (agent) | Flat; portal groups only arrange | Restriction to organizations (at most 50) | Request type, through the portal | **unconfirmed** in Cloud | Workflow, fields, portal form | Request type |
| Zendesk | Ticket form, drop-down fields | Nested values `a::b::c`, up to 66 levels | Per brand; per organization only by theme script | Per field: to submit, to solve | Yes (form and fields) | Fields shown, tags for triggers and reports | Form and its fields |
| Freshservice | Category > Sub category > Item | 3 fixed levels | Global; dynamic sections per client (MSP) | Prompted for agents; requesters **unconfirmed** | **unconfirmed** | Workflow Automator routing | Same field, if shown |
| Zammad | Group, plus custom select or tree select attributes | Group tree up to 10 levels; tree select up to 6 | No setting; workflows (inference) | Group only | Yes; requesters only non-internal fields | Permissions (group), triggers, workflows, overviews | Group allowed to requesters, and attributes |
| GLPI | ITIL category (and Type) | Tree of any depth | Per entity, optionally recursive | By template | Yes; requesters before any follow-up | Template, assignment at creation, rules (SLA), statistics | Service catalog form or visible category |
| osTicket | Help topic | Tree of any depth | No | Web and agents yes; e-mail no | Yes; transient SLA only re-chosen | Department, priority, SLA, assignment, forms, number | Public help topic |
| RT | Queue, plus custom fields | Queues flat; cascading selects | No organizations | Queue; fields by pattern | Yes, with rights in both queues | Rights, lifecycle, fields, scrips | Queue with `CreateTicket` |

| System | Requester sign-in (portal) | Organization-wide view |
| --- | --- | --- |
| Zammad | Password, sign-up, reset; SAML, OIDC, social logins, LDAP, header SSO | Shared organization (default on), see and update |
| GLPI | Local, IMAP, LDAP, CAS, X.509, external ("Other"); no OIDC in core **(source only)** | Right "See tickets created by my groups" |
| osTicket | Ticket number + e-mail with access link; token links; password; LDAP and OAuth2 by plugin | Primary contacts (default) or all members |
| RT | Password (set by admins; reset off by default); `REMOTE_USER`; ExternalAuth | Optional group tickets |
| JSM | Password; SSO with Atlassian Guard | Share per request with organization |
| Zendesk | Own accounts, social, JWT, SAML; anonymous with verification | Per organization or per user |
| Freshservice | Password, Google, SSO per portal | Team sharing, department view per user |

## 8. Naming collisions to watch

The project's glossary already gives several of the words these systems use a different meaning, or
lists them as words to avoid.

- **Category, Type** are listed to avoid for *Asset kind*, and **Item** for *Asset*. All three CTI
  words are therefore taken. On the BMC page read they are attributes that classify configuration
  items, which correspond to our assets (section 1).
- **Service** is a defined term: what the help desk provides to customers. ServiceNow, GLPI and
  Freshservice call the requester's menu a *service catalog*, and BMC asks for the affected
  "product or service".
- **Request, case, issue** are listed to avoid for *Ticket*. Elsewhere they appear in JSM's *request
  type* and *issue type*, ITIL's *service request* and GLPI's ticket Type *Request*.
- **Customer** is our organization. In Zammad and JSM a *customer* is the person, our *requester*,
  and the organization is an *organization*. GLPI calls it an *entity*, BMC a *company*, and
  ServiceNow a *domain* or *tenant*. *Tenant* is listed to avoid.
- **Contact** is listed to avoid for *Requester* and *Key requester*. osTicket's *primary contact*
  resembles our key requester.
- **Queue** is listed to avoid for *Inbox* and *Outbox*. RT and JSM use it for sets of tickets.
- **Group** is listed to avoid for *Role*. In Zammad, ServiceNow, GLPI and Freshservice a group is a
  team that tickets are routed to.
- **Severity, urgency** are listed to avoid for *Priority*. ITIL and ServiceNow derive priority from
  impact and urgency.
- **Form, template, topic** are not in the glossary. Zendesk's and GLPI's *forms*, GLPI's
  *templates* and osTicket's *help topics* are each a different thing.

**Facts about the product today that bear on these words:**
- The product has no agent groups or teams, so "routes to a group" has no counterpart.
- [`docs/domain-rules.md`](../domain-rules.md) lists as out of scope for now "SLAs, contracts and
  billing; a web form or API for requesters; custom ticket states".
- Its sign-in rules cover agents only.

## 9. Not settled

- **CTI's origin.** Whether an older Remedy help desk labelled ticket fields Category / Type / Item.
- **ITIL 4.** What its *Incident Management* practice guide says; it was not read. The ITIL v3 text
  comes from a third-party reproduction.
- **ServiceNow.**
  - The official description of dependent choices.
  - Whether a resolution code is required.
  - Choice lists per domain.
  - Current-release pages on catalog domain separation and user criteria (read only as excerpts).
- **BMC.**
  - When operational categorization is required.
  - Whether service-level targets can be conditioned on categorization.
  - The requester side in Digital Workplace.
- **JSM.**
  - Agents changing the request type in Cloud.
  - SLAs and queues by request type.
  - The default for sharing new requests with the organization; Atlassian's articles disagree.
- **Zendesk.**
  - A native per-organization restriction of forms (none found).
  - An official page on triggers that route by a field.
- **Freshservice.** The exact names of the requester options on Category; passwordless login.
- **Zammad.**
  - Whether triggers can set custom attributes.
  - How the overview "My Organization Tickets" treats secondary organizations.
  - Whether the 6-level limit holds in the new desktop UI.
- **GLPI.**
  - Which release introduced forms.
  - OpenID Connect or SAML plugins (only core was searched).
  - How a ticket's requester group is filled automatically.
- **osTicket.**
  - Whether a parent topic's settings are inherited. The documentation says a child's settings
    override its parent's, but no inheritance code was found.
  - Whether a topic changed by hand adds the new topic's forms.
- **RT.**
  - Whether patterns are enforced on tickets created by e-mail.
  - Whether a group as Requestor gives its members the Requestor's rights.

[hdi-cti]: https://www.thinkhdi.com/library/supportworld/2019/7-steps-incident-categorization
[bmc-cmdb-tiers]: https://docs.helixops.ai/bin/Service-Management/IT-Service-Management/BMC-Helix-CMDB/ac261/Administering/Managing-the-Product-Catalog/Product-categorization/
[itil-v3]: https://www.hci-itil.com/ITIL_v3/books/4_service_operation/service_operation_ch4_2.html

[sn-cat]: https://www.servicenow.com/docs/bundle/zurich-it-service-management/page/product/incident-management/reference/r_CategorizingIncidents.html
[sn-configure]: https://www.servicenow.com/docs/r/QykF2iRSIs6VXztArCSo3w/Rl7Y7VM0dxvClHW1o7RqDw
[sn-create]: https://www.servicenow.com/docs/r/MlbQAgTiiiMOLOw9T36wJg/mG3csKZXKZHxFg1Tbh7Sdw
[sn-dependent]: https://www.servicenow.com/community/developer-forum/dependent-choice-lists/m-p/1821197
[sn-assign-rules]: https://www.servicenow.com/docs/r/platform-administration/table-administration-and-data-management/c_DefineAssignmentRules.html
[sn-assign-module]: https://www.servicenow.com/docs/r/7LhbZn3yz3Q58qhjZoU9iQ/JUPta_fwWYDgSygxll~9Xg
[sn-lookup-example]: https://docs.servicenow.com/bundle/orlando-platform-administration/page/administer/task-table/concept/c_AssignmentLookupRulesExample.html
[sn-rp]: https://www.servicenow.com/docs/r/servicenow-platform/service-catalog/c_RecordProducer.html
[sn-rp-populate]: https://www.servicenow.com/docs/r/servicenow-platform/service-catalog/c_PopulatingRecordData.html
[sn-domain]: https://www.servicenow.com/docs/r/MlbQAgTiiiMOLOw9T36wJg/NT0psPRASwT6F88cJ5r7Iw
[sn-domain-catalog]: https://docs.servicenow.com/bundle/orlando-it-service-management/page/product/service-catalog-management/concept/domain-separation-service-catalog-management.html
[sn-user-criteria]: https://docs.servicenow.com/bundle/newyork-it-service-management/page/product/service-catalog-management/task/t_AppUserCritItemsCat.html

[bmc-cat]: https://docs.helixops.ai/bin/Service-Management/IT-Service-Management/BMC-Helix-ITSM/itsm263/Getting-started/Key-concepts/Categorization/
[bmc-opcat-company]: https://docs.helixops.ai/bin/Service-Management/IT-Service-Management/BMC-Helix-ITSM/itsm251/Administering/Setting-up-and-modifying-Foundation-data-by-using-Application-Administration-Console/Configuring-product-and-operational-catalogs/Configuring-operational-catalogs/
[bmc-assign]: https://docs.helixops.ai/bin/Service-Management/IT-Service-Management/BMC-Helix-ITSM/itsm261/Administering/Configuring-assignments/
[bmc-planning]: https://docs.helixops.ai/bin/Service-Management/IT-Service-Management/BMC-Helix-ITSM-Service-Desk/servicedesk253/Planning/Planning-for-categorization/

[jsm-rt]: https://support.atlassian.com/jira-service-management-cloud/docs/what-are-request-types/
[jsm-rt-vs-wt]: https://support.atlassian.com/jira-service-management-cloud/docs/whats-the-difference-between-request-types-and-issue-types/
[jsm-rt-create]: https://support.atlassian.com/jira-service-management-cloud/docs/create-a-request-type-in-your-company-managed-service-project
[jsm-portal-groups]: https://support.atlassian.com/jira-service-management-cloud/docs/organize-request-types-into-portal-groups/
[jsm-restrict]: https://support.atlassian.com/jira-service-management-cloud/docs/add-or-remove-restrictions-on-request-types/
[jsm-rt-used]: https://support.atlassian.com/jira-service-management-cloud/docs/how-are-request-types-used-in-my-service-project/
[jsm-find]: https://support.atlassian.com/jira-service-management-cloud/docs/what-can-i-do-to-help-customers-find-the-right-request-type/
[jsm-nomatch]: https://support.atlassian.com/jira/kb/customer-request-type-displays-no-match-in-jira/
[jsm-perms]: https://support.atlassian.com/jira-service-management-cloud/docs/change-project-customer-permissions/
[jsm-share]: https://support.atlassian.com/jira/kb/understand-share-options-in-jira-service-management-cloud-portal/
[jsm-auth]: https://support.atlassian.com/jira-service-management-cloud/docs/configure-settings-to-authenticate-your-customers/

[zd-forms]: https://support.zendesk.com/hc/en-us/articles/4408846520858-Creating-multiple-ticket-forms-to-support-different-request-types
[zd-forms-org]: https://support.zendesk.com/hc/en-us/articles/4408886229146-Workflow-Hide-ticket-forms-based-on-a-user-s-organization
[zd-apply]: https://support.zendesk.com/hc/en-us/articles/4408832861210-Applying-ticket-forms-to-tickets
[zd-nested]: https://support.zendesk.com/hc/en-us/articles/203661876-organizing-drop-down-list-options
[zd-fields]: https://support.zendesk.com/hc/en-us/articles/4408883152794-Adding-custom-ticket-fields-to-your-tickets-and-forms
[zd-conditional]: https://support.zendesk.com/hc/en-us/articles/4408834799770-Creating-conditional-ticket-fields
[zd-design]: https://support.zendesk.com/hc/en-us/articles/4408882701338
[zd-about]: https://support.zendesk.com/hc/en-us/articles/4409155792026-The-About-Field
[zd-org-access]: https://support.zendesk.com/hc/en-us/articles/4408893451290
[zd-signin]: https://support.zendesk.com/hc/en-us/articles/4408887573274
[zd-anonymous]: https://support.zendesk.com/hc/en-us/articles/10360295453082

[fs-types]: https://support.freshservice.com/en/support/solutions/articles/156450--different-types-of-ticket-fields-and-what-they-do
[fs-dependent]: https://support.freshservice.com/support/solutions/articles/156451-understanding-dependent-fields
[fs-customize]: https://support.freshservice.com/en/support/solutions/articles/154126-customizing-ticket-fields
[fs-incident-cat]: https://support.freshservice.com/support/solutions/articles/50000000636-creating-incident-categories-in-freshservice
[fs-workflow]: https://support.freshservice.com/support/solutions/articles/50000011807-workflow-automation-scenarios
[fs-msp]: https://msp.support.freshservice.com/support/solutions/articles/50000011294-configure-ticket-form-fields
[fs-portals]: https://support.freshservice.com/support/solutions/articles/50000012091-manage-multiple-requester-portals
[fs-sharing]: https://support.freshservice.com/support/solutions/articles/50000011898-set-up-ticket-sharing-for-admins-
[fd-fields]: https://support.freshdesk.com/support/solutions/articles/50000010094

[z-tag]: https://github.com/zammad/zammad/tree/7.3.1
[zd-commit]: https://github.com/zammad/zammad-admin-documentation/tree/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0
[z-attr-group]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/object_manager_attributes.rb#L164-L209
[z-attr-type]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/object_manager_attributes.rb#L125-L163
[z-attr-tags]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/object_manager_attributes.rb#L399-L425
[z-attr-shared]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/object_manager_attributes.rb#L1782-L1827
[z-group-depth]: https://github.com/zammad/zammad/blob/7.3.1/app/models/group.rb#L197-L199
[z-scope-agent]: https://github.com/zammad/zammad/blob/7.3.1/app/policies/ticket_policy/base_scope.rb#L24-L27
[z-scope-customer]: https://github.com/zammad/zammad/blob/7.3.1/app/policies/ticket_policy/base_scope.rb#L38-L66
[z-policy-shared]: https://github.com/zammad/zammad/blob/7.3.1/app/policies/ticket_policy.rb#L104-L122
[z-attr-types]: https://github.com/zammad/zammad/blob/7.3.1/app/models/object_manager/attribute.rb#L18-L19
[z-ui-depth]: https://github.com/zammad/zammad/blob/7.3.1/app/assets/javascripts/app/controllers/_ui_element/object_manager_attribute.coffee#L508-L509
[z-validator]: https://github.com/zammad/zammad/blob/7.3.1/app/models/object_manager/attribute/data_option_validator.rb#L18-L54
[z-ctl-customer-update]: https://github.com/zammad/zammad/blob/7.3.1/app/controllers/tickets_controller.rb#L261-L266
[z-cw-condition]: https://github.com/zammad/zammad/blob/7.3.1/app/models/core_workflow/condition.rb#L33-L45
[z-cw-validate]: https://github.com/zammad/zammad/blob/7.3.1/app/models/concerns/checks_core_workflow.rb#L48-L72
[z-create-groups]: https://github.com/zammad/zammad/blob/7.3.1/app/models/core_workflow/attributes/group.rb#L30-L44
[z-settings-login]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/settings.rb#L1093-L1197
[z-settings-auth]: https://github.com/zammad/zammad/blob/7.3.1/db/seeds/settings.rb#L1427-L2159
[z-sso]: https://github.com/zammad/zammad/blob/7.3.1/app/controllers/sessions_controller.rb#L48-L74
[z-pw-reset]: https://github.com/zammad/zammad/blob/7.3.1/app/models/user.rb#L445-L463
[z-doc-nocat]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/ai/ai-agents.rst#L70-L73
[z-doc-groups]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/manage/groups/index.rst#L13-L17
[z-doc-tags]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/manage/tags.rst#L4-L8
[z-doc-types]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/objects/types.rst#L134-L141
[z-doc-types-change]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/objects/types.rst#L7-L11
[z-doc-perm]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/objects/permissions.rst#L18-L22
[z-doc-cw]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/core-workflows/how-do-they-work.rst#L95-L147
[z-doc-cw-roles]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/core-workflows/how-do-they-work.rst#L35-L38
[z-doc-cw-example]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/core-workflows/learn-by-example.rst#L48-L62
[z-doc-cw-limits]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/core-workflows/limitations.rst#L13-L26
[z-doc-trigger]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/manage/trigger.rst#L189-L205
[z-doc-overviews]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/manage/overviews.rst#L97-L98
[z-doc-web-groups]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/channels/web.rst#L23-L35
[z-doc-autocreate]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/settings/security/base.rst#L22-L26
[z-doc-onetime]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/settings/security/base.rst#L75-L86
[z-doc-shared]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/manage/organizations/index.rst#L57-L72
[z-doc-objects]: https://github.com/zammad/zammad-admin-documentation/blob/2df4adbfe70292aac3ca0c50e3fdf52feb81ccf0/system/objects.rst#L9-L12

[g-tag]: https://github.com/glpi-project/glpi/tree/12.0.3
[gd-commit]: https://github.com/glpi-project/doc/tree/f868e7fa28f87789a192d891fe9783dd485c47e6
[g-sql-cat]: https://github.com/glpi-project/glpi/blob/12.0.3/install/mysql/glpi-empty.sql#L4113-L4136
[g-cat-class]: https://github.com/glpi-project/glpi/blob/12.0.3/src/ITILCategory.php#L41
[g-cat-labels]: https://github.com/glpi-project/glpi/blob/12.0.3/src/ITILCategory.php#L52-L154
[g-ajax-cat]: https://github.com/glpi-project/glpi/blob/12.0.3/ajax/dropdownTicketCategories.php#L39-L44
[g-ajax-cat-type]: https://github.com/glpi-project/glpi/blob/12.0.3/ajax/dropdownTicketCategories.php#L49-L65
[g-cat-valid]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L3564-L3590
[g-ticket-type]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L102-L104
[g-default-template]: https://github.com/glpi-project/glpi/blob/12.0.3/install/empty_data.php#L9431-L9437
[g-template-fields]: https://github.com/glpi-project/glpi/blob/12.0.3/src/ITILTemplate.php#L320-L327
[g-requester-update]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L610-L618
[g-rules-update]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L1069
[g-template-choice]: https://github.com/glpi-project/glpi/blob/12.0.3/src/CommonITILObject.php#L8346-L8405
[g-autoassign]: https://github.com/glpi-project/glpi/blob/12.0.3/src/CommonITILObject.php#L9782-L9801
[g-autoassign-modes]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L1615-L1636
[g-rule-criteria]: https://github.com/glpi-project/glpi/blob/12.0.3/src/RuleCommonITILObject.php#L705-L710
[g-rule-sla]: https://github.com/glpi-project/glpi/blob/12.0.3/src/RuleTicket.php#L311-L337
[g-stat]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Stat.php#L1816
[g-redirect]: https://github.com/glpi-project/glpi/blob/12.0.3/front/ticket.form.php#L231-L263
[g-form-cat]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Form/Category.php#L45-L56
[g-sql-form-cat]: https://github.com/glpi-project/glpi/blob/12.0.3/install/mysql/glpi-empty.sql#L9819-L9838
[g-sql-form]: https://github.com/glpi-project/glpi/blob/12.0.3/install/mysql/glpi-empty.sql#L9841-L9855
[g-form-access]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Form/AccessControl/ControlType/AllowListConfig.php#L48-L52
[g-form-strategy]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Form/Destination/CommonITILField/ITILCategoryFieldStrategy.php#L42-L69
[g-form-strategy-default]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Form/Destination/CommonITILField/ITILCategoryField.php#L134-L139
[g-form-question]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Form/QuestionType/QuestionTypeItemDropdown.php#L220-L235
[g-default-forms]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Helpdesk/DefaultDataManager.php#L299-L348
[g-selfservice-profile]: https://github.com/glpi-project/glpi/blob/12.0.3/install/empty_data.php#L9096-L9100
[g-selfservice-rights]: https://github.com/glpi-project/glpi/blob/12.0.3/install/empty_data.php#L5981-L5983
[g-canview]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L286-L319
[g-readgroup]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Ticket.php#L5395-L5397
[g-auth-methods]: https://github.com/glpi-project/glpi/blob/12.0.3/src/Auth.php#L104-L121
[g-mail-user]: https://github.com/glpi-project/glpi/blob/12.0.3/src/MailCollector.php#L1088
[g-mail-user-reset]: https://github.com/glpi-project/glpi/blob/12.0.3/src/User.php#L7366-L7396
[gd-cat-advice]: https://github.com/glpi-project/doc/blob/f868e7fa28f87789a192d891fe9783dd485c47e6/source/modules/assistance/categories.rst#L26-L35

[o-tag]: https://github.com/osTicket/osTicket/tree/v1.18.5
[od-commit]: https://github.com/osTicket/docs/tree/f2367c5f7a87e855cd200be0862dc47a3cf14708
[op-commit]: https://github.com/osTicket/osTicket-plugins/tree/67a1450f2f79cec0524385de6ad35207369f32e4
[o-sql-topic]: https://github.com/osTicket/osTicket/blob/v1.18.5/setup/inc/streams/core/install-mysql.sql#L459-L487
[o-sql-topic-form]: https://github.com/osTicket/osTicket/blob/v1.18.5/setup/inc/streams/core/install-mysql.sql#L489-L498
[o-sql-ticket-topic]: https://github.com/osTicket/osTicket/blob/v1.18.5/setup/inc/streams/core/install-mysql.sql#L724
[o-topic-parent]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/staff/helptopic.inc.php#L87-L95
[o-topic-names]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.topic.php#L352-L366
[o-topic-flags]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.topic.php#L69-L71
[o-topic-forms]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.topic.php#L174-L184
[o-number]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.topic.php#L230-L243
[o-client-open]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/client/open.inc.php#L13-L23
[o-required]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L4232-L4237
[o-public-check]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L4255-L4258
[o-email-topic]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L4422-L4434
[o-create-topic]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L4436-L4461
[o-config-close]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.config.php#L241
[o-close-check]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L339-L342
[o-topic-edit]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L3844-L3866
[o-sla-reselect]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L3898-L3902
[o-filter-match]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.topic.php#L638
[o-filter-action]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.filter_action.php#L528-L539
[o-filter-create]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.ticket.php#L4305-L4306
[o-org-filter]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.organization.php#L726
[o-topic-public-tip]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/i18n/en_US/help/tips/manage.helptopic.yaml#L41-L46
[o-accesslink]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.auth.php#L1394-L1456
[o-login-accesslink]: https://github.com/osTicket/osTicket/blob/v1.18.5/login.php#L78-L96
[o-verify-tip]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/i18n/en_US/help/tips/settings.users.yaml#L72-L80
[o-guest]: https://github.com/osTicket/osTicket/blob/v1.18.5/tickets.php#L20-L21
[o-authtoken]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.auth.php#L1312-L1389
[o-client-auth]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.auth.php#L1458-L1479
[o-registration]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/staff/settings-users.inc.php#L69-L88
[o-registration-defaults]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.config.php#L246-L247
[o-org-flags]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.organization.php#L46-L47
[o-org-default]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.organization.php#L622-L627
[o-org-ui]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/staff/templates/org-profile.tmpl.php#L106-L116
[o-org-rule]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/class.user.php#L493-L497
[o-client-list]: https://github.com/osTicket/osTicket/blob/v1.18.5/include/client/tickets.inc.php#L76-L95
[o-doc-topic]: https://github.com/osTicket/docs/blob/f2367c5f7a87e855cd200be0862dc47a3cf14708/Admin/Manage/Help%20Topic.rst#L13
[op-ldap]: https://github.com/osTicket/osTicket-plugins/blob/67a1450f2f79cec0524385de6ad35207369f32e4/auth-ldap/authentication.php#L461
[op-oauth2]: https://github.com/osTicket/osTicket-plugins/blob/67a1450f2f79cec0524385de6ad35207369f32e4/auth-oauth2/oauth2.php#L197

[r-tag]: https://github.com/bestpractical/rt/tree/rt-6.0.4
[r-glossary]: https://github.com/bestpractical/rt/blob/rt-6.0.4/docs/glossary.pod#L32-L36
[r-schema-cf]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/schema.Pg#L546-L592
[r-schema-cfv]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/schema.Pg#L606-L622
[r-schema-org]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/schema.Pg#L363
[r-queue-cfs]: https://github.com/bestpractical/rt/blob/rt-6.0.4/lib/RT/Queue.pm#L440-L451
[r-cf-basedon]: https://github.com/bestpractical/rt/blob/rt-6.0.4/share/html/Admin/CustomFields/Modify.html#L181-L185
[r-cascade-js]: https://github.com/bestpractical/rt/blob/rt-6.0.4/share/html/Elements/EditCustomFieldSelect#L48-L53
[r-cf-assign]: https://github.com/bestpractical/rt/blob/rt-6.0.4/lib/RT/CustomField.pm#L1627-L1638
[r-cf-patterns]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/RT_Config.pm.in#L2462-L2481
[r-validate-cf]: https://github.com/bestpractical/rt/blob/rt-6.0.4/share/html/SelfService/Create.html#L78-L87
[r-setqueue]: https://github.com/bestpractical/rt/blob/rt-6.0.4/lib/RT/Ticket.pm#L1170-L1198
[r-cf-rights]: https://github.com/bestpractical/rt/blob/rt-6.0.4/lib/RT/CustomField.pm#L1750-L1755
[r-doc-queue-move]: https://github.com/bestpractical/rt/blob/rt-6.0.4/docs/ticket_metadata.pod
[r-doc-lifecycle]: https://github.com/bestpractical/rt/blob/rt-6.0.4/docs/customizing/lifecycles.pod#L409-L425
[r-scrip-queuechange]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/initialdata#L228-L235
[r-selfservice-queues]: https://github.com/bestpractical/rt/blob/rt-6.0.4/share/html/SelfService/CreateTicketInQueue.html#L50-L62
[r-selfservice-config]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/RT_Config.pm.in#L4351-L4355
[r-autocreate]: https://github.com/bestpractical/rt/blob/rt-6.0.4/lib/RT/User.pm#L743-L776
[r-reset]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/RT_Config.pm.in#L2109-L2161
[r-remoteuser]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/RT_Config.pm.in#L1619-L1697
[r-externalauth]: https://github.com/bestpractical/rt/blob/rt-6.0.4/docs/authentication.pod#L481-L507
[r-group-tickets]: https://github.com/bestpractical/rt/blob/rt-6.0.4/share/html/SelfService/Elements/MyGroupRequests#L63-L102
[r-group-tickets-config]: https://github.com/bestpractical/rt/blob/rt-6.0.4/etc/RT_Config.pm.in#L4488-L4495
