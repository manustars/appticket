//! Applies the database migrations, and gives a new help desk what it starts with.

use anyhow::Context;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;

/// The asset kinds a new help desk starts with, as `(name, moves with its holder)`: the names the
/// add-ons' example configurations use.
const STARTING_ASSET_KINDS: [(&str, bool); 5] = [
    ("Desktop", false),
    ("Laptop", true),
    ("Network device", false),
    ("Printer", false),
    ("Server", false),
];

/// A topic's names, as `(English, Italian)`.
type Named = (&'static str, &'static str);

/// The topics a new help desk starts with, all seen by requesters (docs/domain-rules.md,
/// "Topics"), as `(English name, Italian name, the topics under it)`.
const STARTING_TOPICS: [(&str, &str, &[Named]); 6] = [
    (
        "Account",
        "Account",
        &[
            ("Unlock", "Sblocco"),
            ("Password reset", "Reimpostazione password"),
            ("New account", "Nuovo account"),
        ],
    ),
    (
        "Software",
        "Software",
        &[("Installation", "Installazione"), ("Problem", "Problema")],
    ),
    ("Hardware", "Hardware", &[("Failure", "Guasto")]),
    ("Network", "Rete", &[("Connection", "Connessione")]),
    ("Mail", "Posta", &[]),
    ("Printing", "Stampa", &[]),
];

/// Applies the migrations the database does not have yet. A database that had none, a new help
/// desk's, then gets the asset kinds and the topics a help desk starts with; one that was already
/// there keeps its lists as they are, even empty.
pub async fn apply(db: &PgPool) -> anyhow::Result<()> {
    let new = !any_applied(db).await?;
    sqlx::migrate!()
        .run(db)
        .await
        .context("applying database migrations")?;
    if new {
        add_starting_asset_kinds(db).await?;
        add_starting_topics(db).await?;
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

/// The migration since which every change of a ticket's state is recorded, first for the add-ons and
/// then in the ticket's history, which migration 0076 filled from those records.
const STATE_CHANGES_RECORDED_SINCE: i64 = 33;

/// The migration since which every change of a ticket's priority is in its history, which could not be
/// filled with those before.
const PRIORITY_CHANGES_RECORDED_SINCE: i64 = 76;

/// Since when the core keeps every change of a ticket's state: when the release that brought it
/// was installed here, which for a help desk newer than that release is when it was made. By the
/// database's clock.
pub async fn state_changes_kept_since(
    db: impl PgExecutor<'_>,
) -> sqlx::Result<Option<OffsetDateTime>> {
    installed_on(db, STATE_CHANGES_RECORDED_SINCE).await
}

/// Since when the core keeps every change of a ticket's priority, likewise.
pub async fn priority_changes_kept_since(
    db: impl PgExecutor<'_>,
) -> sqlx::Result<Option<OffsetDateTime>> {
    installed_on(db, PRIORITY_CHANGES_RECORDED_SINCE).await
}

async fn installed_on(
    db: impl PgExecutor<'_>,
    version: i64,
) -> sqlx::Result<Option<OffsetDateTime>> {
    sqlx::query_scalar("SELECT installed_on FROM _sqlx_migrations WHERE version = $1")
        .bind(version)
        .fetch_optional(db)
        .await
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

/// Adds the topics a new help desk starts with. A topic already there, added by a core that
/// started on the same new database at the same time, is left as it is, and the topics under it
/// go under that one.
async fn add_starting_topics(db: &PgPool) -> anyhow::Result<()> {
    let context = "adding the topics a new help desk starts with";
    for (en, it, children) in STARTING_TOPICS {
        let parent = add_starting_topic(db, None, en, it)
            .await
            .context(context)?;
        for (en, it) in children {
            add_starting_topic(db, Some(parent), en, it)
                .await
                .context(context)?;
        }
    }
    Ok(())
}

/// Adds a topic called `en` and `it` under `parent`, unless one is already called `en` there; the
/// id of the topic called so.
async fn add_starting_topic(
    db: &PgPool,
    parent: Option<uuid::Uuid>,
    en: &str,
    it: &str,
) -> sqlx::Result<uuid::Uuid> {
    sqlx::query(
        "INSERT INTO topics (id, parent_id, names) \
         VALUES ($1, $2, jsonb_build_object('en', $3::text, 'it', $4::text)) \
         ON CONFLICT DO NOTHING",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(parent)
    .bind(en)
    .bind(it)
    .execute(db)
    .await?;
    sqlx::query_scalar(
        "SELECT id FROM topics \
         WHERE parent_id IS NOT DISTINCT FROM $1 AND lower(names ->> 'en') = lower($2)",
    )
    .bind(parent)
    .bind(en)
    .fetch_one(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_kinds;
    use crate::topics;

    /// Every topic as `path in English / path in Italian, seen by requesters or not`, in the
    /// order of the tree.
    async fn topic_paths(db: &PgPool) -> Vec<String> {
        fn walk(list: Vec<topics::Topic>, into: &mut Vec<String>) {
            for topic in list {
                assert!(topic.retired_at.is_none(), "{}", topic.path["en"]);
                into.push(format!(
                    "{} / {}{}",
                    topic.path["en"],
                    topic.path["it"],
                    if topic.seen_by_requesters {
                        ""
                    } else {
                        ", hidden"
                    }
                ));
                walk(topic.children, into);
            }
        }
        let mut into = Vec::new();
        walk(topics::list(db).await.unwrap(), &mut into);
        into
    }

    /// The topics a new help desk starts with (docs/domain-rules.md, "Topics").
    const STARTING_PATHS: [&str; 13] = [
        "Account / Account",
        "Account › New account / Account › Nuovo account",
        "Account › Password reset / Account › Reimpostazione password",
        "Account › Unlock / Account › Sblocco",
        "Hardware / Hardware",
        "Hardware › Failure / Hardware › Guasto",
        "Mail / Posta",
        "Network / Rete",
        "Network › Connection / Rete › Connessione",
        "Printing / Stampa",
        "Software / Software",
        "Software › Installation / Software › Installazione",
        "Software › Problem / Software › Problema",
    ];

    /// A help desk installed new starts with a list of topics, all seen by requesters, so that the
    /// portal is usable on the first day.
    #[sqlx::test(migrations = false)]
    async fn a_new_database_starts_with_the_list_of_topics(db: PgPool) {
        apply(&db).await.unwrap();

        assert_eq!(topic_paths(&db).await, STARTING_PATHS);
    }

    /// A help desk whose database was already there gets no topics: it builds its list itself.
    #[sqlx::test(migrations = false)]
    async fn a_database_already_there_gets_no_topics(db: PgPool) {
        let migrator = sqlx::migrate!();
        let topics = migrator
            .iter()
            .find(|m| &*m.description == "topics")
            .unwrap()
            .version;
        migrator.run_to(topics - 1, &db).await.unwrap();

        apply(&db).await.unwrap();

        assert_eq!(topic_paths(&db).await, Vec::<String>::new());
    }

    /// The core applies the migrations at every start: what the help desk made of the topics it
    /// started with stays as it is, and none comes back.
    #[sqlx::test(migrations = false)]
    async fn a_later_start_leaves_the_topics_as_the_help_desk_made_them(db: PgPool) {
        apply(&db).await.unwrap();
        let listed = topics::list(&db).await.unwrap();
        let mail = listed.iter().find(|t| t.names["en"] == "Mail").unwrap();
        let names = |en: &str, it: &str| {
            crate::sentences::PerLanguage::from([
                ("en".to_owned(), en.to_owned()),
                ("it".to_owned(), it.to_owned()),
            ])
        };
        topics::rename(&db, mail.id, &names("E-mail", "Posta elettronica"))
            .await
            .unwrap();
        topics::create(&db, None, &names("Telephony", "Telefonia"))
            .await
            .unwrap();

        apply(&db).await.unwrap();

        let mut expected: Vec<String> = STARTING_PATHS
            .iter()
            .filter(|p| **p != "Mail / Posta")
            .map(|p| (*p).to_owned())
            .collect();
        expected.insert(4, "E-mail / Posta elettronica".to_owned());
        expected.push("Telephony / Telefonia".to_owned());
        assert_eq!(topic_paths(&db).await, expected);
    }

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
