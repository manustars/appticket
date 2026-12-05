//! Applies the database migrations, and gives a new help desk what it starts with.

use anyhow::Context;
use sqlx::PgPool;

/// The asset kinds a new help desk starts with, as `(name, moves with its holder)`: the names the
/// add-ons' example configurations use.
const STARTING_ASSET_KINDS: [(&str, bool); 5] = [
    ("Desktop", false),
    ("Laptop", true),
    ("Network device", false),
    ("Printer", false),
    ("Server", false),
];

/// Applies the migrations the database does not have yet. A database that had none, a new help
/// desk's, then gets the asset kinds a help desk starts with; one that was already there keeps
/// its list as it is.
pub async fn apply(db: &PgPool) -> anyhow::Result<()> {
    let new = !any_applied(db).await?;
    sqlx::migrate!()
        .run(db)
        .await
        .context("applying database migrations")?;
    if new {
        add_starting_asset_kinds(db).await?;
    }
    Ok(())
}

/// Whether the database has had a migration applied, in sqlx's table of them.
async fn any_applied(db: &PgPool) -> anyhow::Result<bool> {
    let context = "reading which migrations the database has";
    let table: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(db)
        .await
        .context(context)?;
    if !table {
        return Ok(false);
    }
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM _sqlx_migrations WHERE success)")
        .fetch_one(db)
        .await
        .context(context)
}

/// Adds the asset kinds a new help desk starts with. A kind already there, added by a core that
/// started on the same new database at the same time, is left as it is.
async fn add_starting_asset_kinds(db: &PgPool) -> anyhow::Result<()> {
    for (name, moves_with_holder) in STARTING_ASSET_KINDS {
        sqlx::query(
            "INSERT INTO asset_kinds (id, name, moves_with_holder) VALUES ($1, $2, $3) \
             ON CONFLICT DO NOTHING",
        )
        .bind(uuid::Uuid::new_v4())
        .bind(name)
        .bind(moves_with_holder)
        .execute(db)
        .await
        .context("adding the asset kinds a new help desk starts with")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_kinds;

    /// The asset kinds, as `(name, moves with its holder)`, by name.
    async fn kinds(db: &PgPool) -> Vec<(String, bool)> {
        asset_kinds::list(db)
            .await
            .unwrap()
            .into_iter()
            .map(|k| (k.name, k.moves_with_holder))
            .collect()
    }

    /// A help desk installed new starts with a list of asset kinds, so that the add-ons' assets
    /// have kinds to be of; only laptops move with their holder.
    #[sqlx::test(migrations = false)]
    async fn a_new_database_starts_with_the_list_of_asset_kinds(db: PgPool) {
        apply(&db).await.unwrap();

        assert_eq!(
            kinds(&db).await,
            [
                ("Desktop".to_owned(), false),
                ("Laptop".to_owned(), true),
                ("Network device".to_owned(), false),
                ("Printer".to_owned(), false),
                ("Server".to_owned(), false),
            ]
        );
    }

    /// A help desk whose database was already there keeps its list as it is, even an empty one.
    #[sqlx::test(migrations = false)]
    async fn a_database_already_there_keeps_its_list(db: PgPool) {
        sqlx::migrate!().run(&db).await.unwrap();

        apply(&db).await.unwrap();

        assert_eq!(kinds(&db).await, []);
    }

    /// The core applies the migrations at every start: what the help desk made of the list it
    /// started with stays as it is.
    #[sqlx::test(migrations = false)]
    async fn a_later_start_leaves_the_list_as_the_help_desk_made_it(db: PgPool) {
        apply(&db).await.unwrap();
        let listed = asset_kinds::list(&db).await.unwrap();
        let desktop = listed.iter().find(|k| k.name == "Desktop").unwrap();
        asset_kinds::update(&db, desktop.id, "Workstation", false, None)
            .await
            .unwrap();
        let printer = listed.iter().find(|k| k.name == "Printer").unwrap();
        asset_kinds::update(&db, printer.id, "Printer", true, None)
            .await
            .unwrap();

        apply(&db).await.unwrap();

        assert_eq!(
            kinds(&db).await,
            [
                ("Laptop".to_owned(), true),
                ("Network device".to_owned(), false),
                ("Printer".to_owned(), true),
                ("Server".to_owned(), false),
                ("Workstation".to_owned(), false),
            ]
        );
    }

    /// The asset kinds the add-ons' example configurations name, as their default and in their
    /// rules, are on the list a new help desk starts with, so that their assets are not refused.
    #[sqlx::test(migrations = false)]
    async fn the_example_configurations_name_kinds_on_the_list(db: PgPool) {
        apply(&db).await.unwrap();
        let listed: Vec<String> = kinds(&db).await.into_iter().map(|(name, _)| name).collect();

        for (file, text) in [
            (
                "deploy/compose/zabbix.example.toml",
                include_str!("../../deploy/compose/zabbix.example.toml"),
            ),
            (
                "deploy/compose/meshcentral.example.toml",
                include_str!("../../deploy/compose/meshcentral.example.toml"),
            ),
            (
                "addons/zabbix/zabbix.example.toml",
                include_str!("../../addons/zabbix/zabbix.example.toml"),
            ),
            (
                "addons/meshcentral/meshcentral.example.toml",
                include_str!("../../addons/meshcentral/meshcentral.example.toml"),
            ),
        ] {
            let config: toml::Table = text.parse().unwrap();
            let assets = config["assets"].as_table().unwrap();
            let mut named = vec![assets["default_kind"].as_str().unwrap()];
            for rule in assets
                .get("kinds")
                .and_then(|k| k.as_array())
                .into_iter()
                .flatten()
            {
                named.push(rule["kind"].as_str().unwrap());
            }
            for kind in named {
                assert!(
                    listed.iter().any(|k| k.eq_ignore_ascii_case(kind)),
                    "{file} names the kind {kind}, which is not on the list {listed:?}"
                );
            }
        }
    }
}
