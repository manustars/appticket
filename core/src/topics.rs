//! The topics tickets are about: one list the help desk keeps for every customer, a tree of at
//! most three levels, each topic named in every language of the product (ADR 0016). Rules are in
//! docs/domain-rules.md ("Topics"); the database keeps them too (migration 0049).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::types::Json;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{Error, Result, rule};
use crate::proposals::UI_LANGUAGES;
use crate::sentences::PerLanguage;

/// The longest name, in characters, in each language.
const MAX_NAME: usize = 100;

/// What separates the topics of a path: Account › Unlock.
const PATH_SEPARATOR: &str = " › ";

/// A topic as the list shows it, with the topics under it.
#[derive(Debug, Serialize, ToSchema)]
pub struct Topic {
    pub id: Uuid,
    /// None at the top of the list.
    pub parent_id: Option<Uuid>,
    /// Its name in each language of the product, `{"en": "...", "it": "..."}`: in English where it
    /// has none in a language the product speaks since it was named.
    pub names: PerLanguage,
    /// Its place in the list, from the top, in each language of the product as `names` gives it:
    /// `{"en": "Account › Unlock", "it": "Account › Sblocco"}`.
    pub path: PerLanguage,
    /// Its own mark: whether requesters may choose it in the portal, unless a topic above it is
    /// hidden from them. Agents change it; `requesters_see` says what requesters get.
    pub seen_by_requesters: bool,
    /// Whether requesters see it in the portal: it is seen by requesters and so is every topic
    /// above it, as a topic hidden from requesters hides the topics under it whatever their own
    /// mark. It says nothing of retirement: requesters choose among topics that also have no
    /// `retired_at`.
    pub requesters_see: bool,
    /// When it was retired; a retired topic stays on the tickets that have it, and the topics
    /// under it are retired too.
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
    /// The topics under it, by English name.
    #[schema(no_recursion)]
    pub children: Vec<Topic>,
}

/// A ticket's topic, as the ticket and the ticket list give it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketTopic {
    pub id: Uuid,
    /// Its place in the list, from the top, in each language of the product, in English where it
    /// has no name in a language: `{"en": "Account › Unlock", "it": "Account › Sblocco"}`.
    pub path: PerLanguage,
    /// When it was retired: a ticket keeps a retired topic, but it is given to no other.
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
}

/// Every topic of the list, retired ones included, by id, as tickets give it.
pub async fn by_id(db: &PgPool) -> Result<HashMap<Uuid, TicketTopic>> {
    fn walk(topics: Vec<Topic>, into: &mut HashMap<Uuid, TicketTopic>) {
        for topic in topics {
            walk(topic.children, into);
            into.insert(
                topic.id,
                TicketTopic {
                    id: topic.id,
                    path: topic.path,
                    retired_at: topic.retired_at,
                },
            );
        }
    }
    let mut topics = HashMap::new();
    walk(list(db).await?, &mut topics);
    Ok(topics)
}

/// A topic's names to give it: one in each language of the product.
#[derive(Debug, Deserialize, ToSchema)]
pub struct TopicNames {
    /// `{"en": "...", "it": "..."}`, each required.
    pub names: PerLanguage,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    parent_id: Option<Uuid>,
    names: Json<PerLanguage>,
    seen_by_requesters: bool,
    retired_at: Option<OffsetDateTime>,
}

/// The whole list as a tree, each level by English name.
pub async fn list(db: &PgPool) -> Result<Vec<Topic>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, parent_id, names, seen_by_requesters, retired_at FROM topics
         ORDER BY lower(names ->> 'en'), id",
    )
    .fetch_all(db)
    .await?;
    let mut under: HashMap<Option<Uuid>, Vec<Row>> = HashMap::new();
    for row in rows {
        under.entry(row.parent_id).or_default().push(row);
    }
    Ok(tree(
        &mut under,
        None,
        &PerLanguage::new(),
        true,
        UI_LANGUAGES,
    ))
}

/// The topics under `parent`, whose path is `above`, with theirs, named in `languages`; requesters
/// see none of them unless `seen_above`, when they see the parent or there is none.
fn tree(
    under: &mut HashMap<Option<Uuid>, Vec<Row>>,
    parent: Option<Uuid>,
    above: &PerLanguage,
    seen_above: bool,
    languages: &[&str],
) -> Vec<Topic> {
    let rows = under.remove(&parent).unwrap_or_default();
    rows.into_iter()
        .map(|row| {
            let names = in_languages(&row.names.0, languages);
            let path = names
                .iter()
                .map(|(language, name)| {
                    let path = match above.get(language) {
                        Some(above) => format!("{above}{PATH_SEPARATOR}{name}"),
                        None => name.clone(),
                    };
                    (language.clone(), path)
                })
                .collect();
            let requesters_see = seen_above && row.seen_by_requesters;
            Topic {
                id: row.id,
                parent_id: row.parent_id,
                children: tree(under, Some(row.id), &path, requesters_see, languages),
                names,
                path,
                seen_by_requesters: row.seen_by_requesters,
                requesters_see,
                retired_at: row.retired_at,
            }
        })
        .collect()
}

/// A topic's `names` in each of `languages`: its own name in that language, else the English one,
/// as a language the product adds later has no names until they are given.
fn in_languages(names: &PerLanguage, languages: &[&str]) -> PerLanguage {
    languages
        .iter()
        .filter_map(|language| {
            let name = names.get(*language).or_else(|| names.get("en"))?;
            Some(((*language).to_owned(), name.clone()))
        })
        .collect()
}

/// Adds a topic under `parent`, or at the top of the list.
pub async fn create(db: &PgPool, parent: Option<Uuid>, names: &PerLanguage) -> Result<Uuid> {
    let names = clean(names)?;
    let id = Uuid::new_v4();
    let inserted = sqlx::query("INSERT INTO topics (id, parent_id, names) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(parent)
        .bind(Json(&names))
        .execute(db)
        .await;
    match inserted {
        Err(sqlx::Error::Database(e)) if e.constraint() == Some("topics_parent_id_fkey") => {
            Err(Error::NotFound("parent topic"))
        }
        written => refused(db, written, parent, &names).await.map(|_| id),
    }
}

/// Gives a topic other names, in one language or more.
pub async fn rename(db: &PgPool, id: Uuid, names: &PerLanguage) -> Result<()> {
    let names = clean(names)?;
    let parent: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT parent_id FROM topics WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?;
    let Some(parent) = parent else {
        return Err(Error::NotFound("topic"));
    };
    let updated = sqlx::query("UPDATE topics SET names = $2 WHERE id = $1")
        .bind(id)
        .bind(Json(&names))
        .execute(db)
        .await;
    if refused(db, updated, parent, &names).await?.rows_affected() == 0 {
        return Err(Error::NotFound("topic"));
    }
    Ok(())
}

/// Puts a topic under `parent`, or at the top of the list, with the topics under it, which keeps
/// its tickets. A retired topic stays where it is, so that it comes back where it was retired.
pub async fn move_to(db: &PgPool, id: Uuid, parent: Option<Uuid>) -> Result<()> {
    let moved =
        sqlx::query("UPDATE topics SET parent_id = $2 WHERE id = $1 AND retired_at IS NULL")
            .bind(id)
            .bind(parent)
            .execute(db)
            .await;
    let e = match moved {
        Ok(moved) if moved.rows_affected() == 0 => {
            return if exists(db, id).await? {
                rule("the topic is retired and stays where it is: bring it back first")
            } else {
                Err(Error::NotFound("topic"))
            };
        }
        Err(sqlx::Error::Database(e)) => e,
        moved => return Ok(moved.map(|_| ())?),
    };
    match e.constraint() {
        Some("topics_parent_id_fkey") => Err(Error::NotFound("parent topic")),
        // Under itself, which the table refuses, or under a topic under it, which always makes
        // more than three levels.
        Some("topics_check" | "topics_three_levels") if under_itself(db, id, parent).await? => {
            rule("a topic goes neither under itself nor under a topic under it")
        }
        Some("topics_three_levels") => {
            let place = path_of(db, parent).await?;
            if levels_above(db, parent).await? >= 3 {
                rule(format!(
                    "topics go at most three levels deep, and {place} is on the third: move the \
                     topic beside it or higher up"
                ))
            } else {
                rule(format!(
                    "topics go at most three levels deep, and the topics under {} would go \
                     deeper under {place}: move it higher up",
                    path_of(db, Some(id)).await?
                ))
            }
        }
        _ => {
            let names: Json<PerLanguage> =
                sqlx::query_scalar("SELECT names FROM topics WHERE id = $1")
                    .bind(id)
                    .fetch_one(db)
                    .await?;
            refused(db, Err(sqlx::Error::Database(e)), parent, &names.0)
                .await
                .map(|_| ())
        }
    }
}

/// Whether `parent` is the topic `id` or a topic under it.
async fn under_itself(db: &PgPool, id: Uuid, parent: Option<Uuid>) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE up (id, parent_id, depth) AS (
             SELECT id, parent_id, 0 FROM topics WHERE id = $2
             UNION ALL
             SELECT t.id, t.parent_id, u.depth + 1
             FROM topics t JOIN up u ON t.id = u.parent_id WHERE u.depth < 3
         )
         SELECT EXISTS (SELECT 1 FROM up WHERE id = $1)",
    )
    .bind(id)
    .bind(parent)
    .fetch_one(db)
    .await?)
}

/// How many levels go from the top of the list down to `topic`, itself included; none for the top.
async fn levels_above(db: &PgPool, topic: Option<Uuid>) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE up (id, parent_id, depth) AS (
             SELECT id, parent_id, 1 FROM topics WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id, u.depth + 1
             FROM topics t JOIN up u ON t.id = u.parent_id WHERE u.depth < 3
         )
         SELECT count(*) FROM up",
    )
    .bind(topic)
    .fetch_one(db)
    .await?)
}

/// Whether there is a topic `id`.
async fn exists(db: &PgPool, id: Uuid) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM topics WHERE id = $1)")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

/// Marks a topic as seen by requesters or not; one hidden from them hides the topics under it,
/// whatever their own mark, which comes back into force when it is seen again.
pub async fn set_seen_by_requesters(db: &PgPool, id: Uuid, seen: bool) -> Result<()> {
    let updated = sqlx::query("UPDATE topics SET seen_by_requesters = $2 WHERE id = $1")
        .bind(id)
        .bind(seen)
        .execute(db)
        .await?;
    if updated.rows_affected() == 0 {
        return Err(Error::NotFound("topic"));
    }
    Ok(())
}

/// Retires a topic and the topics under it, which the database retires with it: they stay on the
/// tickets that have them and are given to no other. Nothing is deleted.
pub async fn retire(db: &PgPool, id: Uuid) -> Result<()> {
    let retired_now =
        sqlx::query("UPDATE topics SET retired_at = now() WHERE id = $1 AND retired_at IS NULL")
            .bind(id)
            .execute(db)
            .await?
            .rows_affected();
    if retired_now == 0 {
        return if exists(db, id).await? {
            rule("the topic is already retired")
        } else {
            Err(Error::NotFound("topic"))
        };
    }
    Ok(())
}

/// Brings a retired topic back, where it was, under a topic that is not retired or at the top; the
/// topics under it stay retired, each to be brought back on its own.
pub async fn bring_back(db: &PgPool, id: Uuid) -> Result<()> {
    let brought_back =
        sqlx::query("UPDATE topics SET retired_at = NULL WHERE id = $1 AND retired_at IS NOT NULL")
            .bind(id)
            .execute(db)
            .await;
    match brought_back {
        Err(sqlx::Error::Database(e)) if e.constraint() == Some("topics_not_under_retired") => {
            let parent: Option<Uuid> =
                sqlx::query_scalar("SELECT parent_id FROM topics WHERE id = $1")
                    .bind(id)
                    .fetch_one(db)
                    .await?;
            rule(format!(
                "the topic above it, {}, is retired: bring that one back first",
                path_of(db, parent).await?
            ))
        }
        Ok(done) if done.rows_affected() == 0 => {
            if exists(db, id).await? {
                rule("the topic is not retired")
            } else {
                Err(Error::NotFound("topic"))
            }
        }
        done => Ok(done.map(|_| ())?),
    }
}

/// The names trimmed, one in every language of the product and in no other.
fn clean(names: &PerLanguage) -> Result<PerLanguage> {
    if let Some(other) = names
        .keys()
        .find(|language| !UI_LANGUAGES.contains(&language.as_str()))
    {
        return rule(format!(
            "{other:?} is not a language of the product: a topic is named in {}",
            UI_LANGUAGES
                .iter()
                .map(|l| language_name(l))
                .collect::<Vec<_>>()
                .join(" and ")
        ));
    }
    let mut clean = PerLanguage::new();
    for language in UI_LANGUAGES {
        let name = names.get(*language).map(|n| n.trim()).unwrap_or_default();
        let named = language_name(language);
        if name.is_empty() {
            return rule(format!("a topic needs a name in {named}"));
        }
        if name.chars().any(breaks_the_line) {
            return rule(format!(
                "the name in {named} holds a line break or another control character"
            ));
        }
        if name.chars().count() > MAX_NAME {
            return rule(format!(
                "the name in {named} is longer than {MAX_NAME} characters"
            ));
        }
        clean.insert((*language).to_owned(), name.to_owned());
    }
    Ok(clean)
}

/// Whether `c` has no place in a name on one line: a control character, line ends among them, or
/// the line or paragraph separator, which are not control characters but break the line all the
/// same.
fn breaks_the_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// A language of the product by its English name, for the sentences of refusals.
fn language_name(language: &str) -> &str {
    match language {
        "en" => "English",
        "it" => "Italian",
        other => other,
    }
}

/// The outcome of a write of `names` under `parent`, with the database's refusals turned into
/// rules: the database decides, so that two agents naming topics at once cannot both succeed.
async fn refused(
    db: &PgPool,
    written: sqlx::Result<sqlx::postgres::PgQueryResult>,
    parent: Option<Uuid>,
    names: &PerLanguage,
) -> Result<sqlx::postgres::PgQueryResult> {
    let e = match written {
        Err(sqlx::Error::Database(e)) => e,
        written => return Ok(written?),
    };
    // The core cleans the names before they are written; should the database still find one that
    // is not a name, the agent reads what a name is rather than an internal error.
    if e.constraint() == Some("topics_names_check") {
        return rule(format!(
            "a topic is named in {}, each name on one line, trimmed and at most {MAX_NAME} \
             characters",
            UI_LANGUAGES
                .iter()
                .map(|l| language_name(l))
                .collect::<Vec<_>>()
                .join(" and ")
        ));
    }
    if e.constraint() == Some("topics_three_levels") {
        return rule(format!(
            "topics go at most three levels deep, and {} is on the third: add the topic beside it \
             or higher up",
            path_of(db, parent).await?
        ));
    }
    if e.constraint() == Some("topics_not_under_retired") {
        return rule(format!(
            "the topic {} is retired: a topic goes only under one that is not retired",
            path_of(db, parent).await?
        ));
    }
    let Some(language) = e
        .constraint()
        .and_then(|c| c.strip_prefix("topics_name_"))
        .filter(|l| UI_LANGUAGES.contains(l))
    else {
        return Err(sqlx::Error::Database(e).into());
    };
    let name = &names[language];
    // The other topic may have been renamed since; then its name is not known any more.
    let other: Option<(String, bool)> = sqlx::query_as(
        "SELECT names ->> $3, retired_at IS NOT NULL FROM topics
         WHERE parent_id IS NOT DISTINCT FROM $1 AND lower(names ->> $3) = lower($2)",
    )
    .bind(parent)
    .bind(name)
    .bind(language)
    .fetch_optional(db)
    .await?;
    let place = match parent {
        None => "at the top of the list".to_owned(),
        Some(_) => format!("under {}", path_of(db, parent).await?),
    };
    let language = language_name(language);
    match other {
        // A retired topic keeps its name, which the list shows apart from the others.
        Some((other, true)) => rule(format!(
            "a retired topic {place} is already called {other} in {language}: bring it back, or \
             rename it"
        )),
        other => rule(format!(
            "another topic {place} is already called {} in {language}",
            other
                .as_ref()
                .map_or(name.as_str(), |(other, _)| other.as_str()),
        )),
    }
}

/// The English path of the topic `id`, such as Account › Unlock.
pub(crate) async fn path_of(db: &PgPool, id: Option<Uuid>) -> Result<String> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE up (id, parent_id, name, depth) AS (
             SELECT id, parent_id, names ->> 'en', 0 FROM topics WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id, t.names ->> 'en', u.depth + 1
             FROM topics t JOIN up u ON t.id = u.parent_id WHERE u.depth < 3
         )
         SELECT coalesce(string_agg(name, $2 ORDER BY depth DESC), '') FROM up",
    )
    .bind(id)
    .bind(PATH_SEPARATOR)
    .fetch_one(db)
    .await?)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn names(pairs: &[(&str, &str)]) -> PerLanguage {
        pairs
            .iter()
            .map(|(language, name)| ((*language).to_owned(), (*name).to_owned()))
            .collect()
    }

    /// A language the product adds later has no names until they are given: a topic is read in
    /// English there, its path too, while the languages it has names in keep theirs.
    #[test]
    fn a_name_missing_in_a_language_added_later_is_read_in_english() {
        let account = Uuid::new_v4();
        let unlock = Uuid::new_v4();
        let row = |id, parent_id, names: PerLanguage| Row {
            id,
            parent_id,
            names: Json(names),
            seen_by_requesters: true,
            retired_at: None,
        };
        let mut under = HashMap::from([
            (
                None,
                vec![row(
                    account,
                    None,
                    names(&[("en", "Account"), ("it", "Account"), ("de", "Konto")]),
                )],
            ),
            (
                Some(account),
                vec![row(
                    unlock,
                    Some(account),
                    names(&[("en", "Unlock"), ("it", "Sblocco")]),
                )],
            ),
        ]);

        let list = tree(
            &mut under,
            None,
            &PerLanguage::new(),
            true,
            &["de", "en", "it"],
        );

        let unlock = &list[0].children[0];
        assert_eq!(
            unlock.names,
            names(&[("de", "Unlock"), ("en", "Unlock"), ("it", "Sblocco")])
        );
        assert_eq!(
            unlock.path,
            names(&[
                ("de", "Konto › Unlock"),
                ("en", "Account › Unlock"),
                ("it", "Account › Sblocco"),
            ])
        );
    }

    /// The database keeps the rules even when the code above is bypassed: three levels, whether a
    /// topic is added or put under another, names unique among siblings in each language ignoring
    /// case, at the top too, and named in English and Italian only.
    #[sqlx::test]
    async fn the_database_keeps_the_rules(db: PgPool) {
        let insert = |parent: Option<Uuid>, names: Value| {
            let db = db.clone();
            async move {
                let id = Uuid::new_v4();
                sqlx::query("INSERT INTO topics (id, parent_id, names) VALUES ($1, $2, $3)")
                    .bind(id)
                    .bind(parent)
                    .bind(names)
                    .execute(&db)
                    .await
                    .map(|_| id)
            }
        };
        let named = |en: &str, it: &str| json!({"en": en, "it": it});
        let put_under = |id: Uuid, parent: Uuid| {
            let db = db.clone();
            async move {
                sqlx::query("UPDATE topics SET parent_id = $2 WHERE id = $1")
                    .bind(id)
                    .bind(parent)
                    .execute(&db)
                    .await
            }
        };

        let one = insert(None, named("Software", "Software")).await.unwrap();
        let two = insert(Some(one), named("Installation", "Installazione"))
            .await
            .unwrap();
        let three = insert(Some(two), named("Office suite", "Suite per ufficio"))
            .await
            .unwrap();
        assert!(
            insert(Some(three), named("Licence", "Licenza"))
                .await
                .is_err(),
            "a fourth level"
        );
        let other = insert(None, named("Hardware", "Hardware")).await.unwrap();
        let below = insert(Some(other), named("Failure", "Guasto"))
            .await
            .unwrap();
        assert!(
            put_under(other, two).await.is_err(),
            "a topic whose child would be on a fourth level"
        );
        assert!(
            put_under(below, below).await.is_err(),
            "a topic under itself"
        );
        assert!(
            put_under(other, below).await.is_err(),
            "a topic under its own child"
        );

        for (parent, names, why) in [
            (
                None,
                named("SOFTWARE", "Programmi"),
                "an English name at the top",
            ),
            (
                None,
                named("Programs", "software"),
                "an Italian name at the top",
            ),
            (
                Some(one),
                named("installation", "Setup"),
                "an English sibling's name",
            ),
            (None, json!({"en": "Printing"}), "no Italian name"),
            (None, named("Printing", " "), "a blank name"),
            (None, named(" Printing", "Stampa"), "an untrimmed name"),
            (None, named("Printing\nlaser", "Stampa"), "a line break"),
            (
                None,
                named("Printing\u{2028}laser", "Stampa"),
                "a line separator",
            ),
            (
                None,
                named("Printing", "Stampa\u{2029}laser"),
                "a paragraph separator",
            ),
            (None, named(&"x".repeat(101), "Stampa"), "a long name"),
            (
                None,
                json!({"en": "Printing", "it": "Stampa", "de": "Drucken"}),
                "a language the product does not speak",
            ),
            (
                None,
                json!({"en": "Printing", "it": 1}),
                "a name that is no text",
            ),
            (None, json!(["Printing", "Stampa"]), "no object"),
        ] {
            assert!(insert(parent, names).await.is_err(), "{why}");
        }
        insert(Some(other), named("Installation", "Installazione"))
            .await
            .expect("the name of a topic under another parent");
    }

    /// The database keeps a retired topic's children retired, whatever writes it: retiring a topic
    /// retires the topics under it, at every level, at the same time; and no topic that is not
    /// retired goes under a retired one, whether added, put under it or brought back there.
    #[sqlx::test]
    async fn the_database_keeps_retired_topics_children_retired(db: PgPool) {
        let insert = |parent: Option<Uuid>, en: &str| {
            let db = db.clone();
            let names = json!({"en": en, "it": en});
            async move {
                let id = Uuid::new_v4();
                sqlx::query("INSERT INTO topics (id, parent_id, names) VALUES ($1, $2, $3)")
                    .bind(id)
                    .bind(parent)
                    .bind(names)
                    .execute(&db)
                    .await
                    .map(|_| id)
            }
        };
        let run = |sql: &'static str, id: Uuid, other: Option<Uuid>| {
            let db = db.clone();
            async move {
                sqlx::query(sql)
                    .bind(id)
                    .bind(other)
                    .execute(&db)
                    .await
                    .map(|_| ())
            }
        };
        let retired_at = |id: Uuid| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, Option<OffsetDateTime>>(
                    "SELECT retired_at FROM topics WHERE id = $1",
                )
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
            }
        };

        let software = insert(None, "Software").await.unwrap();
        let installation = insert(Some(software), "Installation").await.unwrap();
        let office = insert(Some(installation), "Office suite").await.unwrap();
        let problem = insert(Some(software), "Problem").await.unwrap();
        let mail = insert(None, "Mail").await.unwrap();

        run(
            "UPDATE topics SET retired_at = now() WHERE id = $1 AND $2::uuid IS NULL",
            software,
            None,
        )
        .await
        .unwrap();
        let when = retired_at(software).await.expect("the topic retired");
        for id in [installation, office, problem] {
            assert_eq!(retired_at(id).await, Some(when), "a topic under it");
        }
        assert_eq!(retired_at(mail).await, None, "a topic beside it");

        assert!(
            insert(Some(software), "Licence").await.is_err(),
            "a topic added under a retired one"
        );
        assert!(
            run(
                "UPDATE topics SET parent_id = $2 WHERE id = $1",
                mail,
                Some(installation)
            )
            .await
            .is_err(),
            "a topic put under a retired one"
        );
        assert!(
            run(
                "UPDATE topics SET retired_at = NULL WHERE id = $1 AND $2::uuid IS NULL",
                installation,
                None
            )
            .await
            .is_err(),
            "a topic brought back under a retired one"
        );
        run(
            "UPDATE topics SET retired_at = NULL WHERE id = $1 AND $2::uuid IS NULL",
            software,
            None,
        )
        .await
        .expect("a topic brought back at the top");
        assert_eq!(
            retired_at(installation).await,
            Some(when),
            "a topic under one brought back stays retired"
        );
    }
}
