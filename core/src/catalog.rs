//! What tickets refer to: assets customers own and services the help desk provides (ADR 0002,
//! ADR 0003). Rules are in docs/domain-rules.md ("Customers, assets and services").

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::asset_kinds::AssetKindIcon;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result, rule};
use crate::linked_addons::LinkedAddon;
use crate::requesters::SiteRef;

#[derive(Debug, Serialize, ToSchema)]
pub struct Asset {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub kind_id: Uuid,
    /// The name of its asset kind: laptop, printer, application, licence…
    pub kind: String,
    /// The icon of its asset kind, which the UI draws beside its name.
    pub kind_icon: AssetKindIcon,
    /// Whether its kind moves with its holder; otherwise it stays at its own site.
    pub moves_with_holder: bool,
    pub name: String,
    pub serial_number: Option<String>,
    /// The system UUID its firmware reports (SMBIOS), which identifies the machine across
    /// systems, in the 8-4-4-4-12 form, lower case: supplied by its source, when it has one.
    pub hardware_uuid: Option<Uuid>,
    /// Its own site, one of its customer's.
    pub site: Option<SiteRef>,
    /// The requester it has been given to, of its customer and not departed.
    pub holder: Option<Holder>,
    /// Where it is: its holder's site while it has a holder, when its kind moves with its holder;
    /// its own site otherwise.
    pub at_site: Option<SiteRef>,
    /// The add-on it came from, when an add-on supplies it: only that add-on changes its kind,
    /// name, serial number and site, and retires it.
    pub source_addon: Option<String>,
    /// The display name that add-on gave, if any: agents read it in place of its name.
    pub source_addon_display_name: Option<String>,
    /// The reference that add-on knows it by, which is not an external reference.
    pub reference: Option<String>,
    /// The other add-ons linked to it, by name, each with the reference it knows it by: they
    /// change nothing of it, and only supply live details and links.
    pub linked_addons: Vec<LinkedAddon>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
    /// The asset of its customer that agents linked it into, when they found that it is that one:
    /// this one is retired, and its source is linked to that asset with the reference it knew this
    /// one by, which this one no longer has. Its other linked add-ons, its open link proposals and,
    /// if that asset had none, its holder passed to it too, except on assets linked before the core
    /// did so.
    pub linked_into: Option<AssetRef>,
    /// How many of the tickets linking it are not closed. They are all of its customer's, so that
    /// whoever reads the asset may read them.
    pub active_tickets: i64,
}

/// An asset, by name.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct AssetRef {
    pub id: Uuid,
    pub name: String,
}

/// The requester an asset has been given to.
#[derive(Debug, Serialize, ToSchema)]
pub struct Holder {
    pub id: Uuid,
    pub name: Option<String>,
    /// The first of their addresses.
    pub address: Option<String>,
}

/// An asset as the database gives it, before its sites and holder are put together.
#[derive(sqlx::FromRow)]
struct AssetRow {
    id: Uuid,
    customer_id: Uuid,
    customer_name: String,
    kind_id: Uuid,
    kind: String,
    kind_icon: AssetKindIcon,
    moves_with_holder: bool,
    name: String,
    serial_number: Option<String>,
    hardware_uuid: Option<Uuid>,
    site_id: Option<Uuid>,
    site_name: Option<String>,
    holder_id: Option<Uuid>,
    holder_name: Option<String>,
    holder_address: Option<String>,
    at_site_id: Option<Uuid>,
    at_site_name: Option<String>,
    source_addon: Option<String>,
    source_addon_display_name: Option<String>,
    source_ref: Option<String>,
    linked_addons: sqlx::types::Json<Vec<LinkedAddon>>,
    retired_at: Option<OffsetDateTime>,
    linked_into_id: Option<Uuid>,
    linked_into_name: Option<String>,
    active_tickets: i64,
}

impl From<AssetRow> for Asset {
    fn from(row: AssetRow) -> Asset {
        let site = |id: Option<Uuid>, name: Option<String>| {
            id.zip(name).map(|(id, name)| SiteRef { id, name })
        };
        Asset {
            id: row.id,
            customer_id: row.customer_id,
            customer_name: row.customer_name,
            kind_id: row.kind_id,
            kind: row.kind,
            kind_icon: row.kind_icon,
            moves_with_holder: row.moves_with_holder,
            name: row.name,
            serial_number: row.serial_number,
            hardware_uuid: row.hardware_uuid,
            site: site(row.site_id, row.site_name),
            holder: row.holder_id.map(|id| Holder {
                id,
                name: row.holder_name,
                address: row.holder_address,
            }),
            at_site: site(row.at_site_id, row.at_site_name),
            source_addon: row.source_addon,
            source_addon_display_name: row.source_addon_display_name,
            reference: row.source_ref,
            linked_addons: row.linked_addons.0,
            retired_at: row.retired_at,
            linked_into: row
                .linked_into_id
                .zip(row.linked_into_name)
                .map(|(id, name)| AssetRef { id, name }),
            active_tickets: row.active_tickets,
        }
    }
}

/// The assets picked by the end of the query (`WHERE`, `ORDER BY`, on `assets a` and `asset_kinds
/// k`), with their site and holder, the site each is at (the `asset_sites` view follows its kind),
/// the add-ons linked to each, by name, the asset each was linked into, if any, and how many of the
/// tickets linking each are not closed. The end may be in parts, as `concat!` takes them.
macro_rules! select_assets {
    ($($rest:tt)+) => {
        concat!(
            "SELECT a.id, a.customer_id, c.name AS customer_name, a.kind_id, k.name AS kind,
                    k.icon AS kind_icon, k.moves_with_holder, a.name, a.serial_number, a.hardware_uuid,
                    a.site_id, s.name AS site_name,
                    a.holder_id, h.name AS holder_name,
                    (SELECT ha.address FROM requester_addresses ha WHERE ha.requester_id = h.id
                     ORDER BY ha.created_at, ha.address LIMIT 1) AS holder_address,
                    w.site_id AS at_site_id, ws.name AS at_site_name,
                    a.source_addon, ",
            crate::addons::display_name_of!("a.source_addon"),
            " AS source_addon_display_name,
                    a.source_ref,
                    coalesce((SELECT json_agg(json_build_object('addon', l.addon,
                                                                'addon_display_name', d.display_name,
                                                                'reference', l.reference)
                                              ORDER BY l.addon)
                              FROM asset_linked_addons l JOIN addons d ON d.name = l.addon
                              WHERE l.asset_id = a.id),
                             '[]') AS linked_addons,
                    a.retired_at, a.linked_into AS linked_into_id, li.name AS linked_into_name,
                    (SELECT count(*) FROM ticket_assets ta JOIN tickets t ON t.id = ta.ticket_id
                     WHERE ta.asset_id = a.id AND t.state <> 'closed') AS active_tickets
             FROM assets a
             JOIN customers c ON c.id = a.customer_id
             JOIN asset_kinds k ON k.id = a.kind_id
             LEFT JOIN sites s ON s.id = a.site_id
             LEFT JOIN requesters h ON h.id = a.holder_id
             JOIN asset_sites w ON w.asset_id = a.id
             LEFT JOIN sites ws ON ws.id = w.site_id
             LEFT JOIN assets li ON li.id = a.linked_into
             ",
            $($rest)+
        )
    };
}

/// What agents who manage the catalog set on an asset.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct AssetFields {
    /// Its asset kind, one of the list the help desk manages.
    pub kind_id: Uuid,
    pub name: String,
    /// Empty or left out for none.
    #[serde(default)]
    pub serial_number: Option<String>,
    /// One of the asset's customer's sites that is not retired.
    #[serde(default)]
    pub site_id: Option<Uuid>,
    /// A requester of the asset's customer who has not departed.
    #[serde(default)]
    pub holder_id: Option<Uuid>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Service {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// How many customers use it, the help desk's own organization included: for an agent with a
    /// limited customer access, how many of their customers do, so that the total is left out.
    pub customers: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
}

#[derive(Serialize, ToSchema)]
pub struct ServiceDetail {
    #[serde(flatten)]
    pub service: Service,
    /// The customers that use it, those within the agent's customer access.
    pub used_by: Vec<CustomerRef>,
    /// The assets the service runs on, those of customers within the agent's customer access.
    pub runs_on: Vec<Asset>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct CustomerRef {
    pub id: Uuid,
    pub name: String,
    pub is_help_desk: bool,
}

/// `value` trimmed, refused when nothing is left.
pub(crate) fn text(value: &str, what: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return rule(format!("the {what} cannot be empty"));
    }
    Ok(value.to_owned())
}

/// The customer's assets, active ones first.
pub async fn assets_of(db: &PgPool, customer: Uuid) -> Result<Vec<Asset>> {
    let rows: Vec<AssetRow> = sqlx::query_as(select_assets!(
        "WHERE a.customer_id = $1
         ORDER BY a.retired_at IS NOT NULL, lower(k.name), a.name"
    ))
    .bind(customer)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Asset::from).collect())
}

/// Which assets to list; together, every part given applies.
#[derive(Debug)]
pub struct AssetFilter {
    /// Text found, ignoring case, in the name, the serial number or the holder's name; or part of
    /// the hardware UUID, when it has at least [`HARDWARE_UUID_DIGITS_SEARCHED`] hex digits once
    /// its hyphens and braces are left out ([`hardware_uuid_digits`]).
    pub search: Option<String>,
    pub customer: Option<Uuid>,
    /// The site the asset is at: its holder's while it has one, for a kind that moves with its
    /// holder, its own otherwise.
    pub site: Option<Uuid>,
    pub kind: Option<Uuid>,
    /// The add-on, by name, that is the asset's source or is linked to it.
    pub addon: Option<String>,
    /// A ticket's number: the assets it links. A ticket of a customer outside the access links
    /// none within it, as a number no ticket has.
    pub ticket: Option<i64>,
    /// Retired assets too; otherwise they are left out.
    pub include_retired: bool,
}

/// The fewest digits of a hardware UUID a search finds it by: fewer would find hardware UUIDs by
/// chance in short words, such as a holder called Ada.
const HARDWARE_UUID_DIGITS_SEARCHED: usize = 8;

/// The digits of a hardware UUID `search` may be part of, as an agent types it: in any case, with
/// or without its hyphens and braces. Lower case, as in the stored form without its hyphens;
/// `None` when `search` is anything else, or has too few digits.
fn hardware_uuid_digits(search: &str) -> Option<String> {
    let digits: String = search
        .chars()
        .filter(|c| !matches!(c, '-' | '{' | '}'))
        .collect();
    (digits.len() >= HARDWARE_UUID_DIGITS_SEARCHED && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| digits.to_ascii_lowercase())
}

/// The `LIKE` pattern finding `text` anywhere, its `%`, `_` and `\` standing for themselves; the
/// searches of assets, of tickets and of requesters use it.
pub(crate) fn containing(text: &str) -> String {
    format!(
        "%{}%",
        text.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// The condition that the asset `a` is of a customer within the access bound as `$1`, its
/// [`CustomerAccess::narrowing`]: the one place the reads of assets within an access say it.
macro_rules! within_access {
    () => {
        "($1::uuid[] IS NULL OR a.customer_id = ANY($1))"
    };
}

/// The assets of every customer within the access that `filter` picks, by name.
pub async fn assets_within(
    db: &PgPool,
    access: &CustomerAccess,
    filter: &AssetFilter,
) -> Result<Vec<Asset>> {
    let search = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|search| !search.is_empty());
    let rows: Vec<AssetRow> = sqlx::query_as(select_assets!(
        "WHERE ",
        within_access!(),
        "
           AND ($2 OR a.retired_at IS NULL)
           AND ($3::text IS NULL OR a.name ILIKE $3 OR a.serial_number ILIKE $3
                OR h.name ILIKE $3
                OR replace(a.hardware_uuid::text, '-', '') LIKE '%' || $4::text || '%')
           AND ($5::uuid IS NULL OR a.customer_id = $5)
           AND ($6::uuid IS NULL OR w.site_id = $6)
           AND ($7::uuid IS NULL OR a.kind_id = $7)
           AND ($8::text IS NULL OR a.source_addon = $8
                OR EXISTS (SELECT 1 FROM asset_linked_addons l
                           WHERE l.asset_id = a.id AND l.addon = $8))
           AND ($9::bigint IS NULL
                OR EXISTS (SELECT 1 FROM ticket_assets ta JOIN tickets t ON t.id = ta.ticket_id
                           WHERE ta.asset_id = a.id AND t.number = $9))
         ORDER BY lower(a.name), lower(c.name), a.id"
    ))
    .bind(access.narrowing())
    .bind(filter.include_retired)
    .bind(search.map(containing))
    .bind(search.and_then(hardware_uuid_digits))
    .bind(filter.customer)
    .bind(filter.site)
    .bind(filter.kind)
    .bind(filter.addon.as_deref())
    .bind(filter.ticket)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Asset::from).collect())
}

/// The ids of the active assets of every customer within the access: those the list of assets
/// shows without a filter, for what counts them.
pub async fn active_asset_ids_within(db: &PgPool, access: &CustomerAccess) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT a.id FROM assets a WHERE ",
        within_access!(),
        " AND a.retired_at IS NULL"
    ))
    .bind(access.narrowing())
    .fetch_all(db)
    .await?)
}

/// The assets each of `tickets` links, as pairs of ticket and asset, of customers within the
/// access.
pub async fn assets_of_tickets(
    db: &PgPool,
    tickets: &[Uuid],
    access: &CustomerAccess,
) -> Result<Vec<(Uuid, Uuid)>> {
    Ok(sqlx::query_as(
        "SELECT ticket_id, asset_id FROM ticket_assets
         WHERE ticket_id = ANY($1) AND ($2::uuid[] IS NULL OR customer_id = ANY($2))",
    )
    .bind(tickets)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?)
}

/// One asset, retired or not, with its site, holder and source, as [`assets_of`] lists it; such
/// as an asset an add-on has just supplied, to answer it with.
pub async fn asset(db: &PgPool, id: Uuid) -> Result<Asset> {
    let row: AssetRow = sqlx::query_as(select_assets!("WHERE a.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("asset"))?;
    Ok(row.into())
}

/// The assets the requester holds, by kind.
pub async fn held_by<'e>(db: impl sqlx::PgExecutor<'e>, requester: Uuid) -> Result<Vec<Asset>> {
    let rows: Vec<AssetRow> = sqlx::query_as(select_assets!(
        "WHERE a.holder_id = $1 ORDER BY lower(k.name), a.name"
    ))
    .bind(requester)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Asset::from).collect())
}

/// Passes the assets `requester` holds to `to`, or leaves them without a holder when `to` is
/// `None`: when the requester departs, is moved to another customer or is merged into another.
/// The caller has locked the requester's customer and the requester.
pub(crate) async fn pass_held(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
    to: Option<Uuid>,
) -> Result<()> {
    sqlx::query("UPDATE assets SET holder_id = $2 WHERE holder_id = $1")
        .bind(requester)
        .bind(to)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// An asset as it is stored, with its source and whether it is retired, as an import compares it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct StoredAsset {
    pub id: Uuid,
    pub kind_id: Uuid,
    pub name: String,
    pub serial_number: Option<String>,
    pub hardware_uuid: Option<Uuid>,
    pub site_id: Option<Uuid>,
    pub holder_id: Option<Uuid>,
    pub source_addon: Option<String>,
    /// The display name that add-on gave, if any (see [`crate::addons::shown_name`]).
    pub source_addon_display_name: Option<String>,
    pub retired: bool,
    /// The asset agents linked it into, if any: it is then retired.
    pub linked_into: Option<Uuid>,
}

impl StoredAsset {
    /// What an agent would set to leave the asset as it is.
    pub fn fields(&self) -> AssetFields {
        AssetFields {
            kind_id: self.kind_id,
            name: self.name.clone(),
            serial_number: self.serial_number.clone(),
            site_id: self.site_id,
            holder_id: self.holder_id,
        }
    }
}

/// The [`StoredAsset`]s picked by the end of the query, on `assets`, given in pieces.
macro_rules! stored_assets {
    ($($rest:literal),+) => {
        concat!(
            "SELECT id, kind_id, name, serial_number, hardware_uuid, site_id, holder_id,
                    source_addon, ",
            crate::addons::display_name_of!("assets.source_addon"),
            " AS source_addon_display_name,
                    retired_at IS NOT NULL AS retired, linked_into
             FROM assets ",
            $($rest),+
        )
    };
}

/// What an asset of a customer is recognised by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetKey {
    SerialNumber,
    Name,
}

/// The customer's assets whose serial number or name is `value`, ignoring case, retired ones
/// too: active ones first, then the most recently retired. Nothing is locked.
pub(crate) async fn assets_by<'e>(
    db: impl sqlx::PgExecutor<'e>,
    customer: Uuid,
    key: AssetKey,
    value: &str,
) -> Result<Vec<StoredAsset>> {
    macro_rules! whose {
        ($column:literal) => {
            stored_assets!(
                "WHERE customer_id = $1 AND lower(",
                $column,
                ") = lower($2)
                 ORDER BY retired_at DESC NULLS FIRST, created_at, id"
            )
        };
    }
    let query = match key {
        AssetKey::SerialNumber => whose!("serial_number"),
        AssetKey::Name => whose!("name"),
    };
    Ok(sqlx::query_as(query)
        .bind(customer)
        .bind(value)
        .fetch_all(db)
        .await?)
}

/// The asset as stored, locked against changes (`FOR NO KEY UPDATE`, so that a ticket being
/// linked to it is not kept waiting). An asset is never deleted.
pub(crate) async fn lock_stored(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<StoredAsset> {
    Ok(
        sqlx::query_as(stored_assets!("WHERE id = $1 FOR NO KEY UPDATE"))
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )
}

/// Adds an asset the customer owns, with its details (see [`update_asset`]).
pub async fn create_asset(db: &PgPool, customer: Uuid, fields: &AssetFields) -> Result<Uuid> {
    let mut tx = db.begin().await?;
    crate::customers::lock_active(&mut tx, customer).await?;
    let id = create_asset_in(&mut tx, customer, fields).await?;
    tx.commit().await?;
    Ok(id)
}

/// [`create_asset`], inside the caller's transaction, `customer` locked by the caller.
pub(crate) async fn create_asset_in(
    tx: &mut Transaction<'_, Postgres>,
    customer: Uuid,
    fields: &AssetFields,
) -> Result<Uuid> {
    let details = checked_details(tx, customer, fields).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO assets (id, customer_id, kind_id, name, serial_number, site_id, holder_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(customer)
    .bind(fields.kind_id)
    .bind(details.name)
    .bind(details.serial_number)
    .bind(fields.site_id)
    .bind(fields.holder_id)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Changes an asset's kind, name, serial number, site and holder. The site is one of the asset's
/// customer's that is not retired; the holder is a requester of that customer who has not departed,
/// and a retired asset has none. Agents do not change an offboarded customer's assets, as they add
/// none to it.
pub async fn update_asset(db: &PgPool, id: Uuid, fields: &AssetFields) -> Result<()> {
    let mut tx = db.begin().await?;
    // An asset never changes customer, so its customer can be read before it is locked. The
    // customer is locked first (FOR UPDATE), as by every change to its requesters, sites and
    // assets; under that lock the order of the rest cannot make two such changes wait for each
    // other: here the holder, then the site, then the asset, while retiring a site takes the site,
    // then the requesters and assets at it. The asset is locked only against changes (`FOR NO KEY
    // UPDATE`), so that a ticket being linked to it is not kept waiting.
    let customer: Uuid = sqlx::query_scalar("SELECT customer_id FROM assets WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound("asset"))?;
    crate::customers::lock_active(&mut tx, customer).await?;
    update_asset_in(&mut tx, id, customer, fields).await?;
    tx.commit().await?;
    Ok(())
}

/// [`update_asset`], inside the caller's transaction, the asset's `customer` locked by the caller.
pub(crate) async fn update_asset_in(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    customer: Uuid,
    fields: &AssetFields,
) -> Result<()> {
    let details = checked_details(tx, customer, fields).await?;
    let stored = lock_stored(tx, id).await?;
    if stored.retired && fields.holder_id.is_some() {
        return rule("a retired asset has no holder");
    }
    // What an add-on supplied only its source changes; the holder is the agents' to choose.
    if let Some(addon) = &stored.source_addon
        && (
            fields.kind_id,
            &details.name,
            &details.serial_number,
            fields.site_id,
        ) != (
            stored.kind_id,
            &stored.name,
            &stored.serial_number,
            stored.site_id,
        )
    {
        return only_its_source(
            &stored.name,
            crate::addons::shown_name(addon, stored.source_addon_display_name.as_deref()),
            "changes its kind, name, serial number and site, while agents give it a holder",
        );
    }
    sqlx::query(
        "UPDATE assets SET kind_id = $2, name = $3, serial_number = $4, site_id = $5,
                holder_id = $6
         WHERE id = $1",
    )
    .bind(id)
    .bind(fields.kind_id)
    .bind(details.name)
    .bind(details.serial_number)
    .bind(fields.site_id)
    .bind(fields.holder_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// An asset's name and serial number, cleaned to be stored.
struct CleanDetails {
    name: String,
    serial_number: Option<String>,
}

/// Checks the details of an asset of `customer`, which the caller has locked: refuses those that
/// break a rule, and locks the holder and the site, so that one departing or retired at the same
/// time is waited for. Returns the name and serial number to store.
async fn checked_details(
    tx: &mut Transaction<'_, Postgres>,
    customer: Uuid,
    fields: &AssetFields,
) -> Result<CleanDetails> {
    let name = text(&fields.name, "name")?;
    kind_exists(&mut **tx, fields.kind_id).await?;
    if let Some(holder) = fields.holder_id {
        let departed: Option<bool> = sqlx::query_scalar(
            "SELECT departed_at IS NOT NULL FROM requesters WHERE id = $1 AND customer_id = $2
             FOR SHARE",
        )
        .bind(holder)
        .bind(customer)
        .fetch_optional(&mut **tx)
        .await?;
        match departed {
            None => return rule("the holder is not a requester of the asset's customer"),
            Some(true) => return rule("the holder has departed"),
            Some(false) => {}
        }
    }
    if let Some(site) = fields.site_id {
        let retired: Option<bool> = sqlx::query_scalar(
            "SELECT retired_at IS NOT NULL FROM sites WHERE id = $1 AND customer_id = $2
             FOR SHARE",
        )
        .bind(site)
        .bind(customer)
        .fetch_optional(&mut **tx)
        .await?;
        match retired {
            None => return rule("the site is not one of the asset's customer"),
            Some(true) => return rule("the site is retired"),
            Some(false) => {}
        }
    }
    let serial_number = fields
        .serial_number
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(CleanDetails {
        name,
        serial_number,
    })
}

/// Refuses a kind that is not on the list; kinds are never removed, so the check holds.
async fn kind_exists<'e>(db: impl sqlx::PgExecutor<'e>, kind: Uuid) -> Result<()> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM asset_kinds WHERE id = $1)")
            .bind(kind)
            .fetch_one(db)
            .await?;
    if !exists {
        return Err(Error::NotFound("asset kind"));
    }
    Ok(())
}

/// Retires an asset: it stays on the tickets that refer to it but gets no new links, and it loses
/// its holder. An asset an add-on supplied is retired by that add-on only, when it leaves the
/// add-on's system.
pub async fn retire_asset(db: &PgPool, id: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let asset: Option<StoredAsset> =
        sqlx::query_as(stored_assets!("WHERE id = $1 FOR NO KEY UPDATE"))
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    match asset {
        None => return Err(Error::NotFound("asset")),
        Some(asset) if asset.retired => return rule("the asset is already retired"),
        Some(StoredAsset {
            name,
            source_addon: Some(addon),
            source_addon_display_name,
            ..
        }) => {
            return only_its_source(
                &name,
                crate::addons::shown_name(&addon, source_addon_display_name.as_deref()),
                "retires it, when it leaves the add-on's system",
            );
        }
        Some(_) => {}
    }
    sqlx::query("UPDATE assets SET retired_at = now(), holder_id = NULL WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Refuses an agent's change to an asset `addon` supplied: only its source does `what`. The
/// add-on is named as agents read it.
fn only_its_source<T>(name: &str, addon: &str, what: &str) -> Result<T> {
    rule(format!(
        "the asset {name} comes from the add-on {addon}: only its source {what}"
    ))
}

/// The services picked by the end of the query (joins, `WHERE`, `ORDER BY`, on `services s`), each
/// with how many customers within the access bound as `$2` ([`CustomerAccess::narrowing`]) use it.
macro_rules! select_services {
    ($rest:literal) => {
        concat!(
            "SELECT s.id, s.name, s.description, s.retired_at,
                    (SELECT count(*) FROM customer_services u
                     WHERE u.service_id = s.id
                       AND ($2::uuid[] IS NULL OR u.customer_id = ANY($2))) AS customers
             FROM services s
             ",
            $rest
        )
    };
}

/// The services `$1` picks, all when null.
const SERVICES: &str = select_services!(
    "WHERE $1::uuid IS NULL OR s.id = $1
     ORDER BY s.retired_at IS NOT NULL, s.name"
);

/// Every service, whatever the access, each with how many customers within it use it.
pub async fn services(db: &PgPool, access: &CustomerAccess) -> Result<Vec<Service>> {
    Ok(sqlx::query_as(SERVICES)
        .bind(None::<Uuid>)
        .bind(access.narrowing())
        .fetch_all(db)
        .await?)
}

/// The services a customer uses, each with how many customers within the access use it.
pub async fn services_of(
    db: &PgPool,
    customer: Uuid,
    access: &CustomerAccess,
) -> Result<Vec<Service>> {
    Ok(sqlx::query_as(select_services!(
        "JOIN customer_services cs ON cs.service_id = s.id
         WHERE cs.customer_id = $1
         ORDER BY s.retired_at IS NOT NULL, s.name"
    ))
    .bind(customer)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?)
}

/// A service with the customers within the access that use it and the assets of those customers it
/// runs on: a service does not reveal who else uses it.
pub async fn service_detail(
    db: &PgPool,
    id: Uuid,
    access: &CustomerAccess,
) -> Result<ServiceDetail> {
    let service: Service = sqlx::query_as(SERVICES)
        .bind(id)
        .bind(access.narrowing())
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("service"))?;
    let used_by = sqlx::query_as(
        "SELECT c.id, c.name, c.is_help_desk FROM customers c
         JOIN customer_services cs ON cs.customer_id = c.id
         WHERE cs.service_id = $1 AND ($2::uuid[] IS NULL OR c.id = ANY($2))
         ORDER BY c.is_help_desk DESC, c.name",
    )
    .bind(id)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?;
    let runs_on: Vec<AssetRow> = sqlx::query_as(select_assets!(
        "WHERE a.id IN (SELECT asset_id FROM service_assets WHERE service_id = $1)
           AND ($2::uuid[] IS NULL OR a.customer_id = ANY($2))
         ORDER BY a.name"
    ))
    .bind(id)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?;
    Ok(ServiceDetail {
        service,
        used_by,
        runs_on: runs_on.into_iter().map(Asset::from).collect(),
    })
}

/// Adds a service; the help desk's own organization uses it from the start.
pub async fn create_service(db: &PgPool, name: &str, description: &str) -> Result<Uuid> {
    let name = text(name, "name")?;
    let mut tx = db.begin().await?;
    // Taken before the name, as its use of the service refers to it: linking its assets by hand holds
    // it while waiting for a service being renamed, which waits for a name another service is given.
    sqlx::query("SELECT 1 FROM customers WHERE is_help_desk FOR KEY SHARE")
        .execute(&mut *tx)
        .await?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM services WHERE name = $1)")
        .bind(&name)
        .fetch_one(&mut *tx)
        .await?;
    if taken {
        return rule(format!("there is already a service called {name}"));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO services (id, name, description) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&name)
        .bind(description.trim())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO customer_services (customer_id, service_id)
         SELECT id, $1 FROM customers WHERE is_help_desk",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn update_service(db: &PgPool, id: Uuid, name: &str, description: &str) -> Result<()> {
    let name = text(name, "name")?;
    let mut tx = db.begin().await?;
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM services WHERE name = $1 AND id <> $2)")
            .bind(&name)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if taken {
        return rule(format!("there is already a service called {name}"));
    }
    let updated = sqlx::query("UPDATE services SET name = $2, description = $3 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(description.trim())
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if updated == 0 {
        return Err(Error::NotFound("service"));
    }
    tx.commit().await?;
    Ok(())
}

/// Retires a service: it stays on the tickets that refer to it but gets no new links or users.
pub async fn retire_service(db: &PgPool, id: Uuid) -> Result<()> {
    let retired: Option<bool> =
        sqlx::query_scalar("SELECT retired_at IS NOT NULL FROM services WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?;
    match retired {
        None => Err(Error::NotFound("service")),
        Some(true) => rule("the service is already retired"),
        Some(false) => {
            sqlx::query("UPDATE services SET retired_at = now() WHERE id = $1")
                .bind(id)
                .execute(db)
                .await?;
            Ok(())
        }
    }
}

/// Makes the help desk's own organization a user of every service; run when it is created.
pub async fn help_desk_uses_every_service(
    tx: &mut Transaction<'_, Postgres>,
    customer: Uuid,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO customer_services (customer_id, service_id)
         SELECT $1, id FROM services ON CONFLICT DO NOTHING",
    )
    .bind(customer)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn use_service(db: &PgPool, service: Uuid, customer: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let retired: Option<bool> =
        sqlx::query_scalar("SELECT retired_at IS NOT NULL FROM services WHERE id = $1")
            .bind(service)
            .fetch_optional(&mut *tx)
            .await?;
    match retired {
        None => return Err(Error::NotFound("service")),
        Some(true) => return rule("the service is retired"),
        Some(false) => {}
    }
    let offboarded: Option<bool> =
        sqlx::query_scalar("SELECT offboarded_at IS NOT NULL FROM customers WHERE id = $1")
            .bind(customer)
            .fetch_optional(&mut *tx)
            .await?;
    match offboarded {
        None => return Err(Error::NotFound("customer")),
        Some(true) => return rule("the customer is offboarded"),
        Some(false) => {}
    }
    sqlx::query(
        "INSERT INTO customer_services (customer_id, service_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(customer)
    .bind(service)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The customer stops using the service. Refused for the help desk's own organization, and while
/// tickets of the customer still refer to the service.
pub async fn stop_using_service(db: &PgPool, service: Uuid, customer: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let help_desk: Option<bool> =
        sqlx::query_scalar("SELECT is_help_desk FROM customers WHERE id = $1")
            .bind(customer)
            .fetch_optional(&mut *tx)
            .await?;
    match help_desk {
        None => return Err(Error::NotFound("customer")),
        Some(true) => return rule("the help desk's own organization uses every service"),
        Some(false) => {}
    }
    let tickets: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ticket_services WHERE customer_id = $1 AND service_id = $2",
    )
    .bind(customer)
    .bind(service)
    .fetch_one(&mut *tx)
    .await?;
    if tickets > 0 {
        return rule(format!(
            "{tickets} ticket(s) of this customer refer to the service; unlink it from them first"
        ));
    }
    let removed =
        sqlx::query("DELETE FROM customer_services WHERE customer_id = $1 AND service_id = $2")
            .bind(customer)
            .bind(service)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if removed == 0 {
        return rule("the customer does not use this service");
    }
    tx.commit().await?;
    Ok(())
}

/// Records that the service runs on the asset (an asset of any customer), or no longer does.
pub async fn runs_on(db: &PgPool, service: Uuid, asset: Uuid, linked: bool) -> Result<()> {
    let mut tx = db.begin().await?;
    // Shared-locked before it is checked: linking the asset into another by hand, which passes its
    // services to that one, waits for this change, or this change for the link, and then finds the
    // asset retired and no service running on it.
    sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR SHARE")
        .bind(asset)
        .execute(&mut *tx)
        .await?;
    if linked {
        let ok: Option<(bool, bool)> = sqlx::query_as(
            "SELECT s.retired_at IS NULL, a.retired_at IS NULL FROM services s, assets a
             WHERE s.id = $1 AND a.id = $2",
        )
        .bind(service)
        .bind(asset)
        .fetch_optional(&mut *tx)
        .await?;
        match ok {
            None => return Err(Error::NotFound("service or asset")),
            Some((false, _)) => return rule("the service is retired"),
            Some((_, false)) => return rule("the asset is retired"),
            Some(_) => {}
        }
        sqlx::query(
            "INSERT INTO service_assets (service_id, asset_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(service)
        .bind(asset)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM service_assets WHERE service_id = $1 AND asset_id = $2")
            .bind(service)
            .bind(asset)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The ticket's id and customer, locked, if it is not closed.
async fn open_ticket(tx: &mut Transaction<'_, Postgres>, number: i64) -> Result<(Uuid, Uuid)> {
    let row: Option<(Uuid, Uuid, String)> =
        sqlx::query_as("SELECT id, customer_id, state FROM tickets WHERE number = $1 FOR UPDATE")
            .bind(number)
            .fetch_optional(&mut **tx)
            .await?;
    match row {
        None => Err(Error::NotFound("ticket")),
        Some((_, _, state)) if state == "closed" => {
            rule("the ticket is closed; a closed ticket cannot change")
        }
        Some((id, customer, _)) => Ok((id, customer)),
    }
}

/// Refuses an asset that a ticket of `customer` cannot link: one of another customer, or retired;
/// the refusal names it. The asset stays shared-locked until the transaction ends, so that
/// retiring it waits for the link.
pub(crate) async fn ensure_asset_fits(
    conn: &mut PgConnection,
    asset: Uuid,
    customer: Uuid,
) -> Result<()> {
    let row: Option<(String, bool, bool, String)> = sqlx::query_as(
        "SELECT a.name, a.customer_id = c.id, a.retired_at IS NOT NULL, c.name
         FROM assets a, customers c WHERE a.id = $1 AND c.id = $2
         FOR SHARE OF a",
    )
    .bind(asset)
    .bind(customer)
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        None => Err(Error::NotFound("asset")),
        Some((name, false, _, customer_name)) => rule(format!(
            "the asset {name} belongs to another customer than {customer_name}"
        )),
        Some((name, _, true, _)) => rule(format!("the asset {name} is retired")),
        Some(_) => Ok(()),
    }
}

/// Refuses `assets` for a ticket of `customer` being opened unless each fits it
/// ([`ensure_asset_fits`]), each then shared-locked until the transaction ends. Checked before the
/// ticket is written, so that a refused ticket takes no number; [`link_on_opening`] links them once
/// it is.
pub(crate) async fn ensure_assets_fit(
    conn: &mut PgConnection,
    assets: &[Uuid],
    customer: Uuid,
) -> Result<()> {
    for &asset in assets {
        ensure_asset_fits(&mut *conn, asset, customer).await?;
    }
    Ok(())
}

/// Links `assets`, checked by [`ensure_assets_fit`], to the ticket of `customer` just written, each
/// once however many times it is named.
pub(crate) async fn link_on_opening(
    conn: &mut PgConnection,
    ticket: Uuid,
    customer: Uuid,
    assets: &[Uuid],
) -> Result<()> {
    sqlx::query(
        "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
         SELECT $1, $2, unnest($3::uuid[]) ON CONFLICT DO NOTHING",
    )
    .bind(ticket)
    .bind(customer)
    .bind(assets)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Refuses a service that a ticket of `customer` cannot link: one that is retired, or that the
/// customer does not use; the refusal names it. The service stays shared-locked until the
/// transaction ends, so that retiring it waits for the link; the link's key to the customer's use
/// of the service keeps the customer from stopping meanwhile.
pub(crate) async fn ensure_service_fits(
    conn: &mut PgConnection,
    service: Uuid,
    customer: Uuid,
) -> Result<()> {
    let row: Option<(String, bool, bool, String)> = sqlx::query_as(
        "SELECT s.name, s.retired_at IS NOT NULL,
                EXISTS (SELECT 1 FROM customer_services cs
                        WHERE cs.service_id = s.id AND cs.customer_id = c.id),
                c.name
         FROM services s, customers c WHERE s.id = $1 AND c.id = $2
         FOR SHARE OF s",
    )
    .bind(service)
    .bind(customer)
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        None => Err(Error::NotFound("service")),
        Some((name, true, _, _)) => rule(format!("the service {name} is retired")),
        Some((name, _, false, customer_name)) => rule(format!(
            "the customer {customer_name} does not use the service {name}"
        )),
        Some(_) => Ok(()),
    }
}

/// Fails as the asset not found unless it exists and its customer is within `access`: for an
/// agent, an asset of a customer outside their access does not exist. Nothing is read for access
/// to all customers, so that what is done answers as before.
pub async fn require_asset_within(db: &PgPool, asset: Uuid, access: &CustomerAccess) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    let customer: Uuid = sqlx::query_scalar("SELECT customer_id FROM assets WHERE id = $1")
        .bind(asset)
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("asset"))?;
    access.require_customer(customer, "asset")
}

/// Links an asset of the ticket's customer to the ticket, or unlinks it.
pub async fn link_asset(db: &PgPool, number: i64, asset: Uuid, linked: bool) -> Result<()> {
    let mut tx = db.begin().await?;
    if linked {
        // Taken before the ticket, as by every change that locks both: linking an asset into
        // another by hand and moving its holder hold the asset while they wait for the ticket.
        // Whether it exists and fits is checked once the ticket is known (`ensure_asset_fits`).
        sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR SHARE")
            .bind(asset)
            .execute(&mut *tx)
            .await?;
    }
    let (ticket, customer) = open_ticket(&mut tx, number).await?;
    if linked {
        ensure_asset_fits(&mut tx, asset, customer).await?;
        sqlx::query(
            "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(ticket)
        .bind(customer)
        .bind(asset)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM ticket_assets WHERE ticket_id = $1 AND asset_id = $2")
            .bind(ticket)
            .bind(asset)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE tickets SET updated_at = now(), worked_on_by_agent = true WHERE id = $1")
        .bind(ticket)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Links a service the ticket's customer uses to the ticket, or unlinks it.
pub async fn link_service(db: &PgPool, number: i64, service: Uuid, linked: bool) -> Result<()> {
    let mut tx = db.begin().await?;
    let (ticket, customer) = open_ticket(&mut tx, number).await?;
    if linked {
        ensure_service_fits(&mut tx, service, customer).await?;
        sqlx::query(
            "INSERT INTO ticket_services (ticket_id, customer_id, service_id) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(ticket)
        .bind(customer)
        .bind(service)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM ticket_services WHERE ticket_id = $1 AND service_id = $2")
            .bind(ticket)
            .bind(service)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE tickets SET updated_at = now(), worked_on_by_agent = true WHERE id = $1")
        .bind(ticket)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The links of `tickets` that would not fit `customer` if they moved there, each listed once:
/// every linked asset, since assets belong to the old customer, and the linked services the new
/// customer does not use. Moving removes exactly these ([`unlink_for_move`]).
pub async fn unfit_for_move(
    conn: &mut PgConnection,
    tickets: &[Uuid],
    customer: Uuid,
) -> Result<(Vec<LinkedAsset>, Vec<LinkedService>)> {
    let assets = sqlx::query_as(
        "SELECT a.id, k.name AS kind, a.name FROM assets a JOIN asset_kinds k ON k.id = a.kind_id
         WHERE a.id IN (SELECT asset_id FROM ticket_assets WHERE ticket_id = ANY($1))
         ORDER BY lower(k.name), a.name",
    )
    .bind(tickets)
    .fetch_all(&mut *conn)
    .await?;
    let services = sqlx::query_as(
        "SELECT s.id, s.name FROM services s
         WHERE s.id IN (SELECT service_id FROM ticket_services WHERE ticket_id = ANY($1))
           AND NOT EXISTS (SELECT 1 FROM customer_services cs
                           WHERE cs.customer_id = $2 AND cs.service_id = s.id)
         ORDER BY s.name",
    )
    .bind(tickets)
    .bind(customer)
    .fetch_all(&mut *conn)
    .await?;
    Ok((assets, services))
}

/// Before `tickets` move to `customer`: removes their links that would not fit there (see
/// [`unfit_for_move`]). Returns how many links were removed.
pub async fn unlink_for_move(
    tx: &mut Transaction<'_, Postgres>,
    tickets: &[Uuid],
    customer: Uuid,
) -> Result<i64> {
    let (assets, services) = unfit_for_move(tx, tickets, customer).await?;
    let assets: Vec<Uuid> = assets.into_iter().map(|a| a.id).collect();
    let services: Vec<Uuid> = services.into_iter().map(|s| s.id).collect();
    let assets =
        sqlx::query("DELETE FROM ticket_assets WHERE ticket_id = ANY($1) AND asset_id = ANY($2)")
            .bind(tickets)
            .bind(&assets)
            .execute(&mut **tx)
            .await?
            .rows_affected();
    let services = sqlx::query(
        "DELETE FROM ticket_services WHERE ticket_id = ANY($1) AND service_id = ANY($2)",
    )
    .bind(tickets)
    .bind(&services)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    // Services both customers use stay linked; the foreign keys carry them to the new customer.
    Ok((assets + services) as i64)
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct LinkedAsset {
    pub id: Uuid,
    /// The name of its asset kind.
    pub kind: String,
    pub name: String,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct LinkedService {
    pub id: Uuid,
    pub name: String,
}

pub async fn ticket_links(
    db: &PgPool,
    ticket: Uuid,
) -> Result<(Vec<LinkedAsset>, Vec<LinkedService>)> {
    let assets = sqlx::query_as(
        "SELECT a.id, k.name AS kind, a.name FROM assets a JOIN ticket_assets ta ON ta.asset_id = a.id
         JOIN asset_kinds k ON k.id = a.kind_id
         WHERE ta.ticket_id = $1 ORDER BY lower(k.name), a.name",
    )
    .bind(ticket)
    .fetch_all(db)
    .await?;
    let services = sqlx::query_as(
        "SELECT s.id, s.name FROM services s JOIN ticket_services ts ON ts.service_id = s.id
         WHERE ts.ticket_id = $1 ORDER BY s.name",
    )
    .bind(ticket)
    .fetch_all(db)
    .await?;
    Ok((assets, services))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::tickets::{self, RequesterMove, TicketState};

    use crate::testing::asset_details as fields;

    #[sqlx::test]
    async fn an_asset_has_a_serial_number_a_site_and_a_holder(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let printer = testing::asset_kind(&db, "Printer").await;
        let id = create_asset(
            &db,
            brightfield,
            &fields(printer, "Printer 2F", None, None, None),
        )
        .await
        .unwrap();

        update_asset(
            &db,
            id,
            &fields(
                printer,
                "Printer 2F",
                Some(" SN-0042 "),
                Some(head),
                Some(ada),
            ),
        )
        .await
        .unwrap();
        let asset = &assets_of(&db, brightfield).await.unwrap()[0];
        assert_eq!(asset.serial_number.as_deref(), Some("SN-0042"));
        assert_eq!(
            asset.site.as_ref().map(|s| (s.id, s.name.as_str())),
            Some((head, "Head office"))
        );
        let holder = asset.holder.as_ref().unwrap();
        assert_eq!(
            (holder.id, holder.address.as_deref()),
            (ada, Some("ada@brightfield.test"))
        );

        update_asset(
            &db,
            id,
            &fields(printer, "Printer 2F", Some(" "), None, None),
        )
        .await
        .unwrap();
        let asset = &assets_of(&db, brightfield).await.unwrap()[0];
        assert_eq!(
            (
                asset.serial_number.as_deref(),
                asset.site.is_none(),
                asset.holder.is_none()
            ),
            (None, true, true),
            "all three cleared"
        );

        let set = create_asset(
            &db,
            brightfield,
            &fields(
                printer,
                "Printer 3F",
                Some("SN-0043"),
                Some(head),
                Some(ada),
            ),
        )
        .await
        .unwrap();
        let assets = assets_of(&db, brightfield).await.unwrap();
        let created = assets.iter().find(|a| a.id == set).unwrap();
        assert_eq!(
            (
                created.serial_number.as_deref(),
                created.site.as_ref().map(|s| s.id),
                created.holder.as_ref().map(|h| h.id)
            ),
            (Some("SN-0043"), Some(head), Some(ada)),
            "set when the asset is added"
        );
    }

    #[sqlx::test]
    async fn an_asset_s_site_and_holder_are_its_customer_s_and_active(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let quay = crate::sites::create(&db, harbor, "Quay office", "Molo delle Reti 2")
            .await
            .unwrap();
        let old = crate::sites::create(&db, brightfield, "Old office", "Via del Glicine 3")
            .await
            .unwrap();
        crate::sites::retire(&db, old).await.unwrap();
        let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
        let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
        crate::requesters::depart(&db, lena).await.unwrap();
        let laptop = testing::asset_kind(&db, "Laptop").await;
        let pc = testing::asset(&db, brightfield, "Laptop", "PC-0042").await;

        for (site, holder, why) in [
            (Some(quay), None, "not one of the asset's customer"),
            (
                Some(Uuid::new_v4()),
                None,
                "not one of the asset's customer",
            ),
            (Some(old), None, "retired"),
            (None, Some(ivo), "not a requester of the asset's customer"),
            (
                None,
                Some(Uuid::new_v4()),
                "not a requester of the asset's customer",
            ),
            (None, Some(lena), "departed"),
        ] {
            for result in [
                update_asset(&db, pc, &fields(laptop, "PC-0042", None, site, holder)).await,
                create_asset(
                    &db,
                    brightfield,
                    &fields(laptop, "PC-0043", None, site, holder),
                )
                .await
                .map(|_| ()),
            ] {
                let Err(Error::Rule(refused)) = result else {
                    panic!("{site:?} and {holder:?} accepted");
                };
                assert!(refused.contains(why), "{refused}");
            }
        }
        assert_eq!(assets_of(&db, brightfield).await.unwrap().len(), 1);
    }

    #[sqlx::test]
    async fn an_asset_is_where_its_kind_says(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let lab = crate::sites::create(&db, brightfield, "Lab", "Via del Glicine 3")
            .await
            .unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
        let at_lab = crate::requesters::RequesterDetails {
            site_id: Some(lab),
            ..Default::default()
        };
        crate::requesters::update(&db, ada, &at_lab).await.unwrap();
        let laptop = crate::asset_kinds::create(&db, "Laptop", true, AssetKindIcon::Generic)
            .await
            .unwrap();
        let printer = crate::asset_kinds::create(&db, "Printer", false, AssetKindIcon::Generic)
            .await
            .unwrap();
        let add = |kind: Uuid, name: &'static str, holder: Option<Uuid>| {
            let db = db.clone();
            async move {
                create_asset(
                    &db,
                    brightfield,
                    &fields(kind, name, None, Some(head), holder),
                )
                .await
                .unwrap()
            }
        };
        let with_ada = add(laptop, "PC-0042", Some(ada)).await;
        let with_lena = add(laptop, "PC-0043", Some(lena)).await;
        let spare = add(laptop, "PC-0044", None).await;
        let printer_2f = add(printer, "Printer 2F", Some(ada)).await;

        let at = |assets: &[Asset], id: Uuid| {
            assets
                .iter()
                .find(|a| a.id == id)
                .unwrap()
                .at_site
                .as_ref()
                .map(|s| s.name.clone())
        };
        let assets = assets_of(&db, brightfield).await.unwrap();
        assert_eq!(
            at(&assets, with_ada).as_deref(),
            Some("Lab"),
            "with its holder"
        );
        assert_eq!(
            at(&assets, with_lena),
            None,
            "with a holder at no site, it is at none"
        );
        assert_eq!(
            at(&assets, spare).as_deref(),
            Some("Head office"),
            "at its own site without a holder"
        );
        assert_eq!(
            at(&assets, printer_2f).as_deref(),
            Some("Head office"),
            "a kind that stays at its site"
        );

        // Where it is follows the kind and the holder.
        crate::asset_kinds::update(&db, laptop, "Laptop", false, None)
            .await
            .unwrap();
        crate::asset_kinds::update(&db, printer, "Printer", true, None)
            .await
            .unwrap();
        let assets = assets_of(&db, brightfield).await.unwrap();
        assert_eq!(at(&assets, with_ada).as_deref(), Some("Head office"));
        assert_eq!(at(&assets, printer_2f).as_deref(), Some("Lab"));
    }

    #[sqlx::test]
    async fn a_retired_asset_loses_its_holder(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let laptop = testing::asset_kind(&db, "Laptop").await;
        let pc = create_asset(
            &db,
            brightfield,
            &fields(laptop, "PC-0042", Some("SN-0042"), Some(head), Some(ada)),
        )
        .await
        .unwrap();

        retire_asset(&db, pc).await.unwrap();
        let asset = &assets_of(&db, brightfield).await.unwrap()[0];
        assert!(asset.holder.is_none(), "it lost its holder");
        assert_eq!(
            (
                asset.serial_number.as_deref(),
                asset.site.as_ref().map(|s| s.id)
            ),
            (Some("SN-0042"), Some(head)),
            "it keeps the rest"
        );
        let Err(Error::Rule(why)) = update_asset(
            &db,
            pc,
            &fields(laptop, "PC-0042", Some("SN-0042"), Some(head), Some(ada)),
        )
        .await
        else {
            panic!("a retired asset was given a holder");
        };
        assert!(why.contains("retired"), "{why}");
    }

    #[sqlx::test]
    async fn agents_give_a_supplied_asset_a_holder_but_change_nothing_its_source_supplied(
        db: PgPool,
    ) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let laptop = testing::asset_kind(&db, "Laptop").await;
        let printer = testing::asset_kind(&db, "Printer").await;
        testing::addon(&db, "watchtower").await;
        let supplied = crate::supplied_assets::SuppliedDetails {
            kind: "Laptop".into(),
            name: "PC-0042".into(),
            serial_number: Some("SN-0042".into()),
            hardware_uuid: None,
            site: Some("Head office".into()),
        };
        let pc =
            crate::supplied_assets::supply(&db, "watchtower", brightfield, "host-1", &supplied)
                .await
                .unwrap()
                .asset()
                .id;
        let as_supplied =
            |holder: Option<Uuid>| fields(laptop, "PC-0042", Some("SN-0042"), Some(head), holder);

        update_asset(&db, pc, &as_supplied(Some(ada)))
            .await
            .unwrap();
        let asset = &assets_of(&db, brightfield).await.unwrap()[0];
        assert_eq!(asset.holder.as_ref().map(|h| h.id), Some(ada));
        update_asset(&db, pc, &as_supplied(None)).await.unwrap();

        for changed in [
            fields(printer, "PC-0042", Some("SN-0042"), Some(head), Some(ada)),
            fields(laptop, "PC-0043", Some("SN-0042"), Some(head), Some(ada)),
            fields(laptop, "PC-0042", None, Some(head), Some(ada)),
            fields(laptop, "PC-0042", Some("SN-0042"), None, Some(ada)),
        ] {
            let Err(Error::Rule(why)) = update_asset(&db, pc, &changed).await else {
                panic!("{changed:?} accepted on a supplied asset");
            };
            assert_eq!(
                why,
                "the asset PC-0042 comes from the add-on watchtower: only its source changes its \
                 kind, name, serial number and site, while agents give it a holder"
            );
        }
        let Err(Error::Rule(why)) = retire_asset(&db, pc).await else {
            panic!("an agent retired a supplied asset");
        };
        assert_eq!(
            why,
            "the asset PC-0042 comes from the add-on watchtower: only its source retires it, when \
             it leaves the add-on's system"
        );
        let asset = &assets_of(&db, brightfield).await.unwrap()[0];
        assert_eq!(
            (
                asset.kind_id,
                asset.name.as_str(),
                asset.holder.is_none(),
                asset.retired_at.is_none()
            ),
            (laptop, "PC-0042", true, true),
            "unchanged"
        );
    }

    #[sqlx::test]
    async fn a_ticket_links_only_assets_of_its_customer(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let pc = testing::asset(&db, brightfield, "computer", "PC-0042").await;
        let other = testing::asset(&db, harbor, "printer", "Printer 2F").await;
        let n = testing::ticket(&db, brightfield, None, "a@brightfield.test").await;

        link_asset(&db, n, pc, true).await.unwrap();
        assert!(matches!(
            link_asset(&db, n, other, true).await,
            Err(Error::Rule(_))
        ));
        retire_asset(&db, pc).await.unwrap();
        let ticket = tickets::detail_without_remote_sessions(&db, n)
            .await
            .unwrap();
        assert_eq!(
            ticket.assets.len(),
            1,
            "a retired asset stays on its tickets"
        );
        link_asset(&db, n, pc, false).await.unwrap();
        assert!(
            matches!(link_asset(&db, n, pc, true).await, Err(Error::Rule(_))),
            "retired"
        );
    }

    #[sqlx::test]
    async fn a_ticket_links_only_services_its_customer_uses(db: PgPool) {
        let own = testing::help_desk(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let mail = create_service(&db, "Hosted mail", "").await.unwrap();
        let n = testing::ticket(&db, brightfield, None, "a@brightfield.test").await;
        assert!(matches!(
            link_service(&db, n, mail, true).await,
            Err(Error::Rule(_))
        ));

        use_service(&db, mail, brightfield).await.unwrap();
        link_service(&db, n, mail, true).await.unwrap();
        assert!(
            matches!(
                stop_using_service(&db, mail, brightfield).await,
                Err(Error::Rule(_))
            ),
            "still on a ticket"
        );
        // The help desk uses every service, from the start and for good.
        let parent = testing::ticket(&db, own, None, "p@northgate.test").await;
        link_service(&db, parent, mail, true).await.unwrap();
        assert!(matches!(
            stop_using_service(&db, mail, own).await,
            Err(Error::Rule(_))
        ));
        assert_eq!(
            service_detail(&db, mail, &CustomerAccess::All)
                .await
                .unwrap()
                .used_by
                .len(),
            2
        );
    }

    /// The database keeps an asset's details within the rules even when the code above is
    /// bypassed: its serial number trimmed, its site and holder of its customer, the site not
    /// retired, the holder not departed, and no holder once it is retired.
    #[sqlx::test]
    async fn the_database_keeps_the_asset_rules(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let quay = crate::sites::create(&db, harbor, "Quay office", "Molo delle Reti 2")
            .await
            .unwrap();
        let old = crate::sites::create(&db, brightfield, "Old office", "Via del Glicine 3")
            .await
            .unwrap();
        crate::sites::retire(&db, old).await.unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
        crate::requesters::depart(&db, lena).await.unwrap();
        let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
        let pc = testing::asset(&db, brightfield, "Laptop", "PC-0042").await;
        let set = |column: &'static str, value: Option<Uuid>| {
            let db = db.clone();
            async move {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "UPDATE assets SET {column} = $2 WHERE id = $1"
                )))
                .bind(pc)
                .bind(value)
                .execute(&db)
                .await
            }
        };
        let serial = |value: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query("UPDATE assets SET serial_number = $2 WHERE id = $1")
                    .bind(pc)
                    .bind(value)
                    .execute(&db)
                    .await
            }
        };

        assert!(serial("SN-0042").await.is_ok());
        assert!(serial(" SN-0042").await.is_err(), "an untrimmed serial");
        assert!(serial("").await.is_err(), "a blank serial rather than none");
        assert!(
            set("site_id", Some(quay)).await.is_err(),
            "another customer's site"
        );
        assert!(set("site_id", Some(old)).await.is_err(), "a retired site");
        assert!(
            set("holder_id", Some(ivo)).await.is_err(),
            "another customer's requester"
        );
        assert!(
            set("holder_id", Some(lena)).await.is_err(),
            "a departed holder"
        );
        assert!(set("site_id", Some(head)).await.is_ok());
        assert!(set("holder_id", Some(ada)).await.is_ok());
        let retire = sqlx::query("UPDATE assets SET retired_at = now() WHERE id = $1")
            .bind(pc)
            .execute(&db)
            .await;
        assert!(retire.is_err(), "retired with its holder");

        // What would leave the asset breaking them is refused too.
        let run = |sql: &'static str, id: Uuid| {
            let db = db.clone();
            async move { sqlx::query(sql).bind(id).execute(&db).await }
        };
        assert!(
            run("UPDATE sites SET retired_at = now() WHERE id = $1", head)
                .await
                .is_err(),
            "a site retired with an asset at it"
        );
        assert!(
            run(
                "UPDATE requesters SET departed_at = now() WHERE id = $1",
                ada
            )
            .await
            .is_err(),
            "a holder departed"
        );
        let to_harbor = sqlx::query("UPDATE requesters SET customer_id = $2 WHERE id = $1")
            .bind(ada)
            .bind(harbor)
            .execute(&db)
            .await;
        assert!(to_harbor.is_err(), "a holder moved to another customer");
        let mut tx = db.begin().await.unwrap();
        let removed = sqlx::query("DELETE FROM requesters WHERE id = $1")
            .bind(ada)
            .execute(&mut *tx)
            .await;
        assert!(removed.is_err(), "a holder merged away");
    }

    /// The database keeps the rules when the site is retired, or the holder departs, while the
    /// asset is being put there or given to them, the code bypassed on both sides: whichever
    /// commits second is refused.
    #[sqlx::test]
    async fn the_database_keeps_the_asset_rules_at_the_same_time(db: PgPool) {
        // Waits on locks: it fails rather than hang when they do not go as planned.
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            asset_rules_at_the_same_time(db),
        )
        .await
        .expect("the statements did not end in time");
    }

    async fn asset_rules_at_the_same_time(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
            .await
            .unwrap();
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let pc = testing::asset(&db, brightfield, "Laptop", "PC-0042").await;
        for (first, second, value, refusal) in [
            (
                "UPDATE sites SET retired_at = now() WHERE id = $1",
                "UPDATE assets SET site_id = $2 WHERE id = $1",
                head,
                "an asset cannot be at a retired site",
            ),
            (
                "UPDATE requesters SET departed_at = now() WHERE id = $1",
                "UPDATE assets SET holder_id = $2 WHERE id = $1",
                ada,
                "a departed requester holds no asset",
            ),
        ] {
            let mut tx = db.begin().await.unwrap();
            sqlx::query(first)
                .bind(value)
                .execute(&mut *tx)
                .await
                .unwrap();
            let other = db.clone();
            let meanwhile = tokio::spawn(async move {
                sqlx::query(second)
                    .bind(pc)
                    .bind(value)
                    .execute(&other)
                    .await
            });
            assert!(
                testing::some_statement_waits_for_a_lock(&db).await,
                "{second} did not wait for {first}"
            );
            assert!(!meanwhile.is_finished(), "{second} ended before {first}");
            tx.commit().await.unwrap();
            let why = meanwhile.await.unwrap().unwrap_err().to_string();
            assert!(why.contains(refusal), "{second} after {first}: {why}");
        }
    }

    #[sqlx::test]
    async fn moving_a_ticket_drops_links_that_do_not_fit(db: PgPool) {
        testing::help_desk(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let mail = create_service(&db, "Hosted mail", "").await.unwrap();
        let backup = create_service(&db, "Backup", "").await.unwrap();
        for customer in [brightfield, harbor] {
            use_service(&db, mail, customer).await.unwrap();
        }
        use_service(&db, backup, brightfield).await.unwrap();
        let pc = testing::asset(&db, brightfield, "computer", "PC-0042").await;
        let r = testing::requester(&db, brightfield, "luca.bassi@mail.test").await;
        let n = testing::ticket(&db, brightfield, Some(r), "l1@mail.test").await;
        link_asset(&db, n, pc, true).await.unwrap();
        link_service(&db, n, mail, true).await.unwrap();
        link_service(&db, n, backup, true).await.unwrap();

        let moved = tickets::move_to_customer(
            &db,
            &crate::clock::Clock::system(),
            n,
            harbor,
            RequesterMove::Move,
            testing::desk(&db).await,
            &CustomerAccess::All,
        )
        .await
        .unwrap();
        assert_eq!(
            (moved.moved, moved.unlinked),
            (1, 2),
            "the asset and backup go, mail stays"
        );
        let ticket = tickets::detail_without_remote_sessions(&db, n)
            .await
            .unwrap();
        assert!(ticket.assets.is_empty());
        assert_eq!(
            ticket.services.iter().map(|s| s.id).collect::<Vec<_>>(),
            [mail]
        );
        testing::set_state(&db, n, TicketState::Closed)
            .await
            .unwrap();
        assert!(matches!(
            link_service(&db, n, mail, false).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn a_service_runs_on_assets_of_any_customer(db: PgPool) {
        let own = testing::help_desk(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let server = testing::asset(&db, own, "server", "mail-01").await;
        let nas = testing::asset(&db, brightfield, "storage", "NAS").await;
        let backup = create_service(&db, "Managed backup", "").await.unwrap();
        runs_on(&db, backup, server, true).await.unwrap();
        runs_on(&db, backup, nas, true).await.unwrap();
        assert_eq!(
            service_detail(&db, backup, &CustomerAccess::All)
                .await
                .unwrap()
                .runs_on
                .len(),
            2
        );
        assert!(matches!(
            create_service(&db, "Managed backup", "").await,
            Err(Error::Rule(_))
        ));
    }
}
