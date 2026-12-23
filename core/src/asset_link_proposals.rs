//! Link proposals (docs/domain-rules.md, "Add-ons"; ADR 0002): when an add-on would create an asset
//! and its customer already has an active one with the same hardware UUID, else the same serial
//! number, else the same name, serial numbers and names compared ignoring case, entered by hand or
//! supplied by another add-on, the core records a proposal that the add-on's asset is that one
//! instead of creating a second. Two hardware UUIDs that both exist and differ are two machines,
//! never proposed as one. Agents who manage the catalog accept it, linking the add-on to that asset
//! with its reference (see linked_addons), or discard it, and the add-on's next attempt with that
//! reference then creates its own asset. When agents link the asset it matched into another by hand,
//! an open proposal is about that one from then on, or is discarded when they could not accept it.

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::catalog::AssetRef;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result, rule};
use crate::supplied_assets::reference_of_another_customer;

/// What the asset the add-on would supply has in common with the asset it matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum MatchedBy {
    /// The same hardware UUID.
    HardwareUuid,
    /// The same serial number, ignoring case.
    SerialNumber,
    /// The same name, ignoring case.
    Name,
}

/// Where a link proposal stands: open until an agent decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
enum State {
    Open,
    Accepted,
    Discarded,
}

/// A proposal that the asset an add-on would supply is an asset its customer already has.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct AssetLinkProposal {
    pub id: Uuid,
    /// The add-on that would supply the asset.
    pub addon: String,
    /// The display name that add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// The add-on's own reference for the asset it would supply.
    pub reference: String,
    pub customer_id: Uuid,
    /// The name the add-on sent last.
    pub name: String,
    /// The serial number the add-on sent last, if any.
    pub serial_number: Option<String>,
    /// The hardware UUID the add-on sent last, as the core keeps it, if any.
    pub hardware_uuid: Option<Uuid>,
    /// What the two assets had in common when the proposal was recorded: a hardware UUID decides
    /// over a serial number, which decides over a name.
    pub matched_by: MatchedBy,
    /// The asset it is about, of the same customer: the one it matched or, once agents linked that
    /// one into another by hand, the one they chose.
    pub asset_id: Uuid,
    /// That asset's name as it is now.
    pub asset_name: String,
    /// That asset's hardware UUID as it is now, if any: when both it and `hardware_uuid` exist and
    /// differ, as they may once either changed after the proposal was recorded, the two assets are
    /// two machines.
    pub asset_hardware_uuid: Option<Uuid>,
    /// The asset it matched, which `matched_by` is about, when agents linked it into another by
    /// hand since; none while it is `asset_id`.
    #[sqlx(json(nullable))]
    pub matched_asset: Option<AssetRef>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The proposals picked by the end of the query (on `asset_link_proposals p`), with the name of the
/// asset each is about, and the one it matched when agents linked that into another since.
macro_rules! select_proposals {
    ($rest:literal) => {
        concat!(
            "SELECT p.id, p.addon, ",
            crate::addons::display_name_of!("p.addon"),
            " AS addon_display_name,
                    p.reference, p.customer_id, p.name, p.serial_number,
                    p.hardware_uuid, p.matched_by, p.asset_id, a.name AS asset_name,
                    a.hardware_uuid AS asset_hardware_uuid, p.created_at,
                    CASE WHEN m.id IS NOT NULL
                         THEN json_build_object('id', m.id, 'name', m.name) END AS matched_asset
             FROM asset_link_proposals p
             JOIN assets a ON a.id = p.asset_id
             LEFT JOIN assets m ON m.id = p.matched_asset_id
             ",
            $rest
        )
    };
}

/// When `addon` would create the asset of `customer` it knows by `reference`, the link proposal
/// it gets instead, if any: the open one for that reference, already recorded, now showing the
/// `name`, `serial_number` and `hardware_uuid` the add-on sends, or a new one when the customer
/// has an active asset that matches (see [`matching`]). An open proposal stays open, proposing the
/// same asset for the same reason, even when the asset it matched was renamed or retired since, or
/// what the add-on sends now would match another or none: an agent decides; only linking that asset
/// into another by hand changes the asset it is about (see [`carry_over`]). None when there is no
/// match, or when agents discarded a proposal for that reference: the add-on then creates its own
/// asset. The caller has locked the customer, so that two attempts at once do not both find no
/// proposal.
pub(crate) async fn proposed(
    tx: &mut Transaction<'_, Postgres>,
    addon: &str,
    customer: Uuid,
    reference: &str,
    name: &str,
    serial_number: Option<&str>,
    hardware_uuid: Option<Uuid>,
) -> Result<Option<AssetLinkProposal>> {
    let open: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, customer_id FROM asset_link_proposals
         WHERE addon = $1 AND reference = $2 AND state = $3
         FOR UPDATE",
    )
    .bind(addon)
    .bind(reference)
    .bind(State::Open)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((id, owner)) = open {
        if owner != customer {
            return rule(reference_of_another_customer(reference));
        }
        sqlx::query(
            "UPDATE asset_link_proposals SET name = $2, serial_number = $3, hardware_uuid = $4
             WHERE id = $1",
        )
        .bind(id)
        .bind(name)
        .bind(serial_number)
        .bind(hardware_uuid)
        .execute(&mut **tx)
        .await?;
        return Ok(Some(read(tx, id).await?));
    }
    // The open proposal for that reference may have been accepted, for another customer, while
    // this was waiting for it: the reference then belongs to that customer's asset.
    if crate::linked_addons::linked_by(tx, addon, reference)
        .await?
        .is_some()
    {
        return rule(reference_of_another_customer(reference));
    }
    let discarded: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM asset_link_proposals
                        WHERE addon = $1 AND reference = $2 AND customer_id = $3
                          AND state = $4)",
    )
    .bind(addon)
    .bind(reference)
    .bind(customer)
    .bind(State::Discarded)
    .fetch_one(&mut **tx)
    .await?;
    if discarded {
        return Ok(None);
    }
    let Some((asset, matched_by)) =
        matching(tx, addon, customer, name, serial_number, hardware_uuid).await?
    else {
        return Ok(None);
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO asset_link_proposals (id, addon, reference, customer_id, asset_id,
                                           matched_by, name, serial_number, hardware_uuid)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(addon)
    .bind(reference)
    .bind(customer)
    .bind(asset)
    .bind(matched_by)
    .bind(name)
    .bind(serial_number)
    .bind(hardware_uuid)
    .execute(&mut **tx)
    .await
    .map_err(|e| match e {
        // The same reference, proposed at the same time for another customer: the customer
        // locked keeps out the attempts for this one.
        sqlx::Error::Database(d) if d.constraint() == Some("asset_link_proposals_one_open") => {
            Error::Rule(reference_of_another_customer(reference))
        }
        other => other.into(),
    })?;
    Ok(Some(read(tx, id).await?))
}

/// The link proposal as stored.
async fn read(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<AssetLinkProposal> {
    Ok(sqlx::query_as(select_proposals!("WHERE p.id = $1"))
        .bind(id)
        .fetch_one(&mut **tx)
        .await?)
}

/// The active asset of `customer` that `addon` is neither the source of nor linked to with the
/// `hardware_uuid` the add-on sent, else the serial number, else the name, serial numbers and names
/// compared ignoring case; the oldest when several have it. An asset whose hardware UUID differs
/// from the one sent is another machine and never matches, whatever its serial number or name; two
/// hardware UUIDs differ only when both exist, so a missing one blocks nothing.
async fn matching(
    tx: &mut Transaction<'_, Postgres>,
    addon: &str,
    customer: Uuid,
    name: &str,
    serial_number: Option<&str>,
    hardware_uuid: Option<Uuid>,
) -> Result<Option<(Uuid, MatchedBy)>> {
    // Two assets in the add-on's system are two assets: one it is linked to is as its own. The
    // assets of another machine are left out before the oldest is taken, so that an older one
    // does not hide a younger one that is the same machine.
    macro_rules! oldest_where {
        ($matches:literal) => {
            concat!(
                "SELECT a.id FROM assets a
                 WHERE a.customer_id = $1 AND ",
                $matches,
                " AND a.retired_at IS NULL
                   AND a.source_addon IS DISTINCT FROM $2
                   AND NOT EXISTS (SELECT 1 FROM asset_linked_addons l
                                   WHERE l.asset_id = a.id AND l.addon = $2)
                   AND (a.hardware_uuid IS NULL OR $3::uuid IS NULL OR a.hardware_uuid = $3)
                 ORDER BY a.created_at, a.id
                 LIMIT 1"
            )
        };
    }
    let keys = hardware_uuid
        .map(|_| {
            (
                oldest_where!("a.hardware_uuid = $3"),
                None,
                MatchedBy::HardwareUuid,
            )
        })
        .into_iter()
        .chain(serial_number.map(|serial| {
            (
                oldest_where!("lower(a.serial_number) = lower($4)"),
                Some(serial),
                MatchedBy::SerialNumber,
            )
        }))
        .chain([(
            oldest_where!("lower(a.name) = lower($4)"),
            Some(name),
            MatchedBy::Name,
        )]);
    for (query, value, matched_by) in keys {
        let mut query = sqlx::query_scalar(query)
            .bind(customer)
            .bind(addon)
            .bind(hardware_uuid);
        if let Some(value) = value {
            query = query.bind(value);
        }
        let found: Option<Uuid> = query.fetch_optional(&mut **tx).await?;
        if let Some(asset) = found {
            return Ok(Some((asset, matched_by)));
        }
    }
    Ok(None)
}

/// The open link proposals on the customer's assets, oldest first.
pub async fn open_of(db: &PgPool, customer: Uuid) -> Result<Vec<AssetLinkProposal>> {
    Ok(sqlx::query_as(select_proposals!(
        "WHERE p.customer_id = $1 AND p.state = $2 ORDER BY p.created_at, p.id"
    ))
    .bind(customer)
    .bind(State::Open)
    .fetch_all(db)
    .await?)
}

/// Fails as the link proposal not found unless it exists and its customer is within `access`: for
/// an agent, a link proposal on an asset of a customer outside their access does not exist.
/// Checked before anything is done on the proposal for them. Nothing is read for access to all
/// customers, so that what is done answers as before, a refusal of the role first.
pub async fn require_within(db: &PgPool, id: Uuid, access: &CustomerAccess) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    let customer: Uuid =
        sqlx::query_scalar("SELECT customer_id FROM asset_link_proposals WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?
            .ok_or(Error::NotFound("link proposal"))?;
    access.require_customer(customer, "link proposal")
}

/// Accepts an open link proposal, for `agent`: the add-on is linked to the asset it is about, with
/// its reference, and from then on finds that asset by it, changing nothing of it. Refused when the
/// asset was retired meanwhile, when the add-on is linked to it already by another reference, or
/// when the hardware UUID the add-on sent last and the asset's both exist and differ by now;
/// agents do not change an offboarded customer's catalog.
pub async fn accept(db: &PgPool, id: Uuid, agent: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let open = lock_open(&mut tx, id).await?;
    let stored = crate::catalog::lock_stored(&mut tx, open.asset).await?;
    if stored.retired {
        return rule(format!(
            "the asset {} is retired: an add-on is linked only to an active asset",
            stored.name
        ));
    }
    crate::linked_addons::ensure_not_linked(&mut tx, &open.addon, open.asset, &stored.name).await?;
    // Two hardware UUIDs differ only when both exist; then the add-on's asset and this one are two
    // machines, and the add-on, once linked, would be refused every supply for sending another.
    if let (Some(sent), Some(its)) = (open.hardware_uuid, stored.hardware_uuid)
        && sent != its
    {
        let addon = crate::addons::read_shown_name(&mut *tx, &open.addon).await?;
        return rule(format!(
            "the add-on {addon} sends the hardware UUID {sent} and {} has {its}: they are two \
             machines, so the link proposal can only be discarded",
            stored.name
        ));
    }
    // Accepted first: the database makes a link only for an accepted proposal.
    decide(&mut tx, id, agent, State::Accepted).await?;
    crate::linked_addons::link(&mut tx, id, &open.addon, &open.reference, &stored).await?;
    tx.commit().await?;
    Ok(())
}

/// Discards an open link proposal, for `agent`: the add-on's next attempt with its reference creates
/// its own asset. Agents do not change an offboarded customer's catalog.
pub async fn discard(db: &PgPool, id: Uuid, agent: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    lock_open(&mut tx, id).await?;
    decide(&mut tx, id, agent, State::Discarded).await?;
    tx.commit().await?;
    Ok(())
}

/// Passes the open link proposals about `from` to `into`, the asset `agent` links it into by hand,
/// in that link's transaction, once the add-ons of `from` are linked to `into`: each still says which
/// asset it matched, and by what. Those agents could not accept there are discarded for `agent`,
/// rather than left for them to discard one by one: those of an add-on that is the source of `into`
/// or linked to it, whose other reference is another asset of its system, and those whose hardware
/// UUID differs from that of `into` or of `from`, which are one machine, and not the add-on's. The
/// caller has locked the customer, as accepting and discarding do, and both assets.
pub(crate) async fn carry_over(
    tx: &mut Transaction<'_, Postgres>,
    from: Uuid,
    into: Uuid,
    agent: Uuid,
) -> Result<()> {
    sqlx::query(
        "UPDATE asset_link_proposals p
         SET state = $4, decided_at = now(), decided_by = $3
         FROM assets i, assets f
         WHERE p.asset_id = $1 AND p.state = $5 AND i.id = $2 AND f.id = $1
           AND (p.addon = i.source_addon
                OR EXISTS (SELECT 1 FROM asset_linked_addons l
                           WHERE l.asset_id = i.id AND l.addon = p.addon)
                OR p.hardware_uuid <> i.hardware_uuid
                OR p.hardware_uuid <> f.hardware_uuid)",
    )
    .bind(from)
    .bind(into)
    .bind(agent)
    .bind(State::Discarded)
    .bind(State::Open)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE asset_link_proposals
         SET asset_id = $2, matched_asset_id = coalesce(matched_asset_id, asset_id)
         WHERE asset_id = $1 AND state = $3",
    )
    .bind(from)
    .bind(into)
    .bind(State::Open)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// An open proposal, locked: its add-on, the reference it would supply an asset with, the asset it
/// is about and the hardware UUID the add-on sent last.
#[derive(sqlx::FromRow)]
struct OpenProposal {
    state: State,
    addon: String,
    reference: String,
    asset: Uuid,
    /// The hardware UUID the add-on sent last.
    hardware_uuid: Option<Uuid>,
}

/// Locks the proposal's customer, refused when offboarded, then the proposal, refused unless it is
/// open.
async fn lock_open(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<OpenProposal> {
    // A proposal never changes customer, so its customer can be read before it is locked; the
    // customer is locked first, as by supplying an asset.
    let customer: Uuid =
        sqlx::query_scalar("SELECT customer_id FROM asset_link_proposals WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Error::NotFound("link proposal"))?;
    crate::customers::lock_active(tx, customer).await?;
    let proposal: OpenProposal = sqlx::query_as(
        "SELECT state, addon, reference, asset_id AS asset, hardware_uuid
         FROM asset_link_proposals
         WHERE id = $1
         FOR UPDATE",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if proposal.state != State::Open {
        return rule("the link proposal is no longer open");
    }
    Ok(proposal)
}

/// Records that `agent` decided the open proposal, accepting or discarding it.
async fn decide(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    agent: Uuid,
    state: State,
) -> Result<()> {
    sqlx::query(
        "UPDATE asset_link_proposals SET state = $3, decided_at = now(), decided_by = $2
         WHERE id = $1",
    )
    .bind(id)
    .bind(agent)
    .bind(state)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supplied_assets::{Supplied, SuppliedDetails, supply};
    use crate::testing::{self, refusal};

    fn laptop(name: &str, serial: Option<&str>) -> SuppliedDetails {
        SuppliedDetails {
            kind: "Laptop".to_owned(),
            name: name.to_owned(),
            serial_number: serial.map(str::to_owned),
            hardware_uuid: None,
            site: None,
        }
    }

    /// The proposal supplying gave instead of an asset, failing the test on anything else.
    fn proposal(supplied: Supplied) -> AssetLinkProposal {
        match supplied {
            Supplied::LinkProposed(proposal) => *proposal,
            other => panic!("no link proposal: {other:?}"),
        }
    }

    /// The asset supplying created, failing the test on anything else.
    fn created(supplied: Supplied) -> Uuid {
        match supplied {
            Supplied::Asset {
                asset,
                created: true,
            } => asset.id,
            other => panic!("not created: {other:?}"),
        }
    }

    /// An asset of `customer` entered by hand, with a serial number if given.
    async fn by_hand(db: &PgPool, customer: Uuid, name: &str, serial: Option<&str>) -> Uuid {
        let kind = testing::asset_kind(db, "Laptop").await;
        crate::catalog::create_asset(
            db,
            customer,
            &testing::asset_details(kind, name, serial, None, None),
        )
        .await
        .unwrap()
    }

    #[sqlx::test]
    async fn an_asset_matching_one_of_its_customer_s_is_proposed_as_a_link_instead(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        testing::addon(&db, "watchtower").await;
        testing::addon(&db, "netscope").await;
        let pc = by_hand(&db, brightfield, "PC-0042", None).await;
        let numbered = by_hand(&db, brightfield, "PC-0043", Some("SN-7")).await;
        let old = by_hand(&db, brightfield, "PC-0001", Some("SN-1")).await;
        crate::catalog::retire_asset(&db, old).await.unwrap();
        by_hand(&db, harbor, "PC-0099", Some("SN-99")).await;
        let theirs = created(
            supply(&db, "netscope", brightfield, "n-1", &laptop("SRV-01", None))
                .await
                .unwrap(),
        );
        created(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-9",
                &laptop("PRN-01", None),
            )
            .await
            .unwrap(),
        );

        // The same name, ignoring case, as an asset entered by hand.
        let by_name = proposal(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-1",
                &laptop("pc-0042", None),
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            (
                by_name.asset_id,
                by_name.asset_name.as_str(),
                by_name.matched_by,
                by_name.addon.as_str(),
                by_name.reference.as_str(),
                by_name.name.as_str(),
            ),
            (
                pc,
                "PC-0042",
                MatchedBy::Name,
                "watchtower",
                "host-1",
                "pc-0042"
            )
        );
        // The serial number decides over the name, which another asset has.
        let by_serial = proposal(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-2",
                &laptop("PC-0042", Some("sn-7")),
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            (by_serial.asset_id, by_serial.matched_by),
            (numbered, MatchedBy::SerialNumber)
        );
        // An asset another add-on supplied matches too.
        let supplied_by_another = proposal(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-3",
                &laptop("srv-01", None),
            )
            .await
            .unwrap(),
        );
        assert_eq!(supplied_by_another.asset_id, theirs);

        // The add-on's own assets, retired assets and other customers' assets do not match.
        for (reference, details) in [
            ("host-10", laptop("prn-01", None)),
            ("host-11", laptop("PC-0001", Some("SN-1"))),
            ("host-12", laptop("PC-0099", Some("SN-99"))),
        ] {
            created(
                supply(&db, "watchtower", brightfield, reference, &details)
                    .await
                    .unwrap(),
            );
        }

        // Sending the same asset again records no second proposal while one is open, but the
        // proposal shows what the add-on sends now, even when that would match nothing.
        let again = proposal(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-1",
                &laptop("Ada's laptop", Some("SN-0077")),
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            (
                again.id,
                again.name.as_str(),
                again.serial_number.as_deref(),
                again.asset_id,
                again.matched_by,
            ),
            (
                by_name.id,
                "Ada's laptop",
                Some("SN-0077"),
                pc,
                MatchedBy::Name
            )
        );
        // It stays open when the asset it matched is renamed or retired meanwhile: an agent
        // decides.
        let kind = testing::asset_kind(&db, "Laptop").await;
        crate::catalog::update_asset(&db, pc, &testing::asset_fields(kind, "PC-0042 old"))
            .await
            .unwrap();
        crate::catalog::retire_asset(&db, pc).await.unwrap();
        let after_retiring = proposal(
            supply(
                &db,
                "watchtower",
                brightfield,
                "host-1",
                &laptop("Ada's laptop", None),
            )
            .await
            .unwrap(),
        );
        assert_eq!(
            (
                after_retiring.id,
                after_retiring.asset_name.as_str(),
                after_retiring.serial_number.as_deref()
            ),
            (by_name.id, "PC-0042 old", None)
        );
        let open = open_of(&db, brightfield).await.unwrap();
        assert_eq!(
            open.iter().map(|p| p.id).collect::<Vec<_>>(),
            [by_name.id, by_serial.id, supplied_by_another.id]
        );
        assert!(open_of(&db, harbor).await.unwrap().is_empty());
        let mut created_by_watchtower: Vec<String> = crate::catalog::assets_of(&db, brightfield)
            .await
            .unwrap()
            .into_iter()
            .filter(|a| a.source_addon.as_deref() == Some("watchtower"))
            .map(|a| a.name)
            .collect();
        created_by_watchtower.sort();
        assert_eq!(
            created_by_watchtower,
            ["PC-0001", "PC-0099", "PRN-01", "prn-01"],
            "only the assets that matched nothing were created"
        );
        // The reference stays with its customer while it is proposed.
        assert_eq!(
            refusal(
                supply(
                    &db,
                    "watchtower",
                    harbor,
                    "host-1",
                    &laptop("PC-0042", None)
                )
                .await
            ),
            "the reference host-1 belongs to another customer: a reference names one asset of one \
             customer"
        );
    }

    #[sqlx::test]
    async fn after_a_discard_the_addon_s_next_attempt_creates_its_own_asset(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        testing::addon(&db, "watchtower").await;
        let carla = testing::agent(&db, "carla@northgate.test").await;
        let pc = by_hand(&db, brightfield, "PC-0042", Some("SN-0042")).await;
        by_hand(&db, harbor, "PC-0099", None).await;
        let host = laptop("PC-0042", Some("SN-0042"));
        let first = proposal(
            supply(&db, "watchtower", brightfield, "host-1", &host)
                .await
                .unwrap(),
        );

        discard(&db, first.id, carla).await.unwrap();
        assert!(open_of(&db, brightfield).await.unwrap().is_empty());
        assert_eq!(
            refusal(discard(&db, first.id, carla).await),
            "the link proposal is no longer open"
        );
        assert!(matches!(
            discard(&db, Uuid::new_v4(), carla).await,
            Err(Error::NotFound("link proposal"))
        ));
        let own = created(
            supply(&db, "watchtower", brightfield, "host-1", &host)
                .await
                .unwrap(),
        );
        assert_ne!(own, pc, "a second asset, the add-on's own");
        let supplied_again = supply(&db, "watchtower", brightfield, "host-1", &host)
            .await
            .unwrap();
        assert_eq!(
            (supplied_again.asset().id, supplied_again.created()),
            (own, false),
            "from then on its reference updates it"
        );
        assert!(open_of(&db, brightfield).await.unwrap().is_empty());

        // Agents change nothing of an offboarded customer's catalog.
        let other = proposal(
            supply(
                &db,
                "watchtower",
                harbor,
                "host-2",
                &laptop("pc-0099", None),
            )
            .await
            .unwrap(),
        );
        crate::customers::offboard(&db, harbor).await.unwrap();
        assert_eq!(
            refusal(discard(&db, other.id, carla).await),
            "the customer is offboarded"
        );
        assert_eq!(open_of(&db, harbor).await.unwrap().len(), 1);
    }

    /// The database keeps link proposals within the rules even when the code above is bypassed:
    /// at most one open proposal for a reference of an add-on, about an asset of the same customer,
    /// and a decided one says by whom.
    #[sqlx::test]
    async fn the_database_keeps_one_open_link_proposal_per_reference(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        testing::addon(&db, "watchtower").await;
        let carla = testing::agent(&db, "carla@northgate.test").await;
        let pc = by_hand(&db, brightfield, "PC-0042", None).await;
        let theirs = by_hand(&db, harbor, "PC-0099", None).await;
        let insert = |reference: &'static str,
                      customer: Uuid,
                      asset: Uuid,
                      state: &'static str,
                      decided_by: Option<Uuid>| {
            let db = db.clone();
            async move {
                sqlx::query(
                    "INSERT INTO asset_link_proposals (id, addon, reference, customer_id, asset_id,
                                                       matched_by, name, state, decided_at,
                                                       decided_by)
                     VALUES ($1, 'watchtower', $2, $3, $4, 'name', 'PC-0042', $5,
                             CASE WHEN $5 = 'open' THEN NULL ELSE now() END, $6)",
                )
                .bind(Uuid::new_v4())
                .bind(reference)
                .bind(customer)
                .bind(asset)
                .bind(state)
                .bind(decided_by)
                .execute(&db)
                .await
            }
        };

        assert!(
            insert("host-1", brightfield, pc, "open", None)
                .await
                .is_ok()
        );
        assert!(
            insert("host-1", brightfield, pc, "open", None)
                .await
                .is_err(),
            "a second open proposal for the reference"
        );
        assert!(
            insert("host-1", brightfield, pc, "discarded", Some(carla))
                .await
                .is_ok(),
            "discarded ones stay beside it"
        );
        assert!(
            insert("host-2", brightfield, pc, "discarded", None)
                .await
                .is_err(),
            "discarded by nobody"
        );
        assert!(
            insert("host-3", brightfield, theirs, "open", None)
                .await
                .is_err(),
            "an asset of another customer"
        );
        assert!(
            insert(" host-4", brightfield, pc, "open", None)
                .await
                .is_err(),
            "an untrimmed reference"
        );
    }
}
