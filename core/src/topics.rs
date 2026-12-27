//! The topics tickets are about: one list the help desk keeps for every customer, a tree of at
//! most three levels, each topic named in every language of the product (ADR 0016). Rules are in
//! docs/domain-rules.md ("Topics"); the database keeps them too (migration 0049).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::error::DatabaseError;
use sqlx::postgres::PgQueryResult;
use sqlx::types::Json;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{Error, Result, crossed_another_change, rule};
use crate::proposals::UI_LANGUAGES;
use crate::sentences::{PerLanguage, breaks_the_line};

/// The SQL condition that `$column`, a topic's id, is that of the topic in the parameter `$topic`
/// or of one under it; it holds for every row when the parameter is null. Expands to a literal, to
/// put into `concat!`.
///
/// The topic and the topics under it are read once, as an array, so that the tickets that have
/// them are looked up by their index; checked ticket by ticket, as `IN (subquery)` beside other
/// conditions is, every ticket would be read.
macro_rules! topic_or_under {
    ($column:literal, $topic:literal) => {
        concat!(
            "(",
            $topic,
            "::uuid IS NULL OR ",
            $column,
            " = ANY (ARRAY (
                 WITH RECURSIVE under (id) AS (
                     SELECT ",
            $topic,
            "::uuid
                     UNION ALL
                     SELECT tp.id FROM topics tp JOIN under u ON tp.parent_id = u.id
                 )
                 SELECT id FROM under)))"
        )
    };
}
pub(crate) use topic_or_under;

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
pub async fn by_id(db: impl PgExecutor<'_>) -> Result<HashMap<Uuid, TicketTopic>> {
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

/// A topic agents can give a ticket, as add-ons read it.
#[derive(Debug, Serialize, ToSchema)]
pub struct TopicToGive {
    pub id: Uuid,
    /// Its place in the list, from the top, in each language of the product, in English where it
    /// has no name in a language: `{"en": "Account › Unlock", "it": "Account › Sblocco"}`.
    pub path: PerLanguage,
}

/// The topics agents can give a ticket, at every level: those not retired, each followed by the
/// topics under it, each level by English name. Whether requesters see them does not matter.
pub async fn to_give(db: &PgPool) -> Result<Vec<TopicToGive>> {
    fn walk(topics: Vec<Topic>, into: &mut Vec<TopicToGive>) {
        // A retired topic's topics are retired with it.
        for topic in topics.into_iter().filter(|t| t.retired_at.is_none()) {
            into.push(TopicToGive {
                id: topic.id,
                path: topic.path,
            });
            walk(topic.children, into);
        }
    }
    let mut topics = Vec::new();
    walk(list(db).await?, &mut topics);
    Ok(topics)
}

/// A topic a requester may choose in the portal, with the topics under it they may choose too.
#[derive(Debug, Serialize, ToSchema)]
pub struct OfferedTopic {
    pub id: Uuid,
    /// Its name in each language of the product, `{"en": "...", "it": "..."}`: in English where it
    /// has none in a language the product speaks since it was named.
    pub names: PerLanguage,
    /// The topics under it requesters may choose, by English name.
    #[schema(no_recursion)]
    pub children: Vec<OfferedTopic>,
}

/// The topics requesters may choose in the portal, as a tree, each level by English name: those
/// requesters see that are not retired. A topic hidden from requesters, or retired, takes the
/// topics under it away with it.
pub async fn offered_to_requesters(db: &PgPool) -> Result<Vec<OfferedTopic>> {
    fn offered(topics: Vec<Topic>) -> Vec<OfferedTopic> {
        topics
            .into_iter()
            .filter(|topic| topic.requesters_see && topic.retired_at.is_none())
            .map(|topic| OfferedTopic {
                id: topic.id,
                names: topic.names,
                children: offered(topic.children),
            })
            .collect()
    }
    Ok(offered(list(db).await?))
}

/// Whether requesters may choose the topic `id` in the portal, as `offered_to_requesters` offers
/// it: it and every topic above it seen by requesters and not retired. Each is shared-locked until
/// the transaction ends, one at a time from the top of the list down, the order in which retiring
/// takes the topics under it, so that hiding, retiring or moving any of them meanwhile waits for
/// the transaction or is seen here; a topic moved since its place was read is not offered.
pub(crate) async fn lock_if_offered_to_requesters(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<bool> {
    let from_the_top: Vec<Uuid> = sqlx::query_scalar(
        "WITH RECURSIVE up (id, parent_id, depth) AS (
             SELECT id, parent_id, 0 FROM topics WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id, u.depth + 1
             FROM topics t JOIN up u ON t.id = u.parent_id WHERE u.depth < 3
         )
         SELECT id FROM up ORDER BY depth DESC",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let mut above = None;
    for topic in from_the_top {
        let locked: Option<(Option<Uuid>, bool)> = sqlx::query_as(
            "SELECT parent_id, seen_by_requesters AND retired_at IS NULL FROM topics
             WHERE id = $1 FOR SHARE",
        )
        .bind(topic)
        .fetch_optional(&mut *conn)
        .await?;
        match locked {
            Some((parent, true)) if parent == above => above = Some(topic),
            _ => return Ok(false),
        }
    }
    Ok(above == Some(id))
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
pub async fn list(db: impl PgExecutor<'_>) -> Result<Vec<Topic>> {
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
    match refuse_if_crossed(inserted)? {
        Ok(_) => Ok(id),
        Err(e) if e.constraint() == Some("topics_parent_id_fkey") => {
            Err(Error::NotFound("parent topic"))
        }
        Err(e) => refused(db, e, parent, &names).await,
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
    match refuse_if_crossed(updated)? {
        Ok(done) if done.rows_affected() == 0 => Err(Error::NotFound("topic")),
        Ok(_) => Ok(()),
        Err(e) => refused(db, e, parent, &names).await,
    }
}

/// A write of the list as the database answered it: done, or refused for the caller to put into
/// words.
type Written = std::result::Result<PgQueryResult, Box<dyn DatabaseError>>;

/// A write's result, as `Written`, but for a write that crossed another change of the list, which
/// is refused, to be tried again, and an error that is not the database's, which is internal:
/// retiring a topic locks the topics under it while adding or moving one locks the topics above,
/// so two agents changing the same branch at once may cross (`crossed_another_change`).
fn refuse_if_crossed(written: sqlx::Result<PgQueryResult>) -> Result<Written> {
    match written {
        Ok(done) => Ok(Ok(done)),
        Err(sqlx::Error::Database(e)) if crossed_another_change(e.as_ref()) => {
            tracing::warn!(error = %e, "a change of the topics crossed another, to be tried again");
            rule("the topics changed meanwhile: reload them and try again")
        }
        Err(sqlx::Error::Database(e)) => Ok(Err(e)),
        Err(e) => Err(e.into()),
    }
}

/// The refusal of a change that found nothing to change on the topic `id`: `why` when the topic
/// exists, and not found when it does not.
async fn unchanged<T>(db: &PgPool, id: Uuid, why: &str) -> Result<T> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM topics WHERE id = $1)")
        .bind(id)
        .fetch_one(db)
        .await?;
    if exists {
        rule(why)
    } else {
        Err(Error::NotFound("topic"))
    }
}

/// Puts a topic under `parent`, or at the top of the list, with the topics under it, which keeps
/// its tickets. A retired topic moves too and stays retired, so that one retired with the topic
/// above it can be brought back elsewhere.
pub async fn move_to(db: &PgPool, id: Uuid, parent: Option<Uuid>) -> Result<()> {
    let moved = sqlx::query("UPDATE topics SET parent_id = $2 WHERE id = $1")
        .bind(id)
        .bind(parent)
        .execute(db)
        .await;
    let e = match refuse_if_crossed(moved)? {
        Ok(done) if done.rows_affected() == 0 => return Err(Error::NotFound("topic")),
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    // The database counts the levels before it looks for the parent, so that a parent that does
    // not exist may be refused as too deep: it is looked for first.
    let above = ancestors(db, parent).await?;
    if parent.is_some() && above.is_empty() {
        return Err(Error::NotFound("parent topic"));
    }
    match e.constraint() {
        // Under itself, which the table refuses, or under a topic under it, which always makes
        // more than three levels; a retired topic under it is refused as retired before the
        // levels are counted, but a place outside it is what the agent needs all the same.
        Some("topics_check" | "topics_three_levels" | "topics_not_under_retired")
            if above.iter().any(|(up, _)| *up == id) =>
        {
            rule(
                "a topic goes neither under itself nor under a topic under it: choose a place \
                 outside it",
            )
        }
        Some("topics_three_levels") if above.len() >= 3 => rule(format!(
            "topics go at most three levels deep, and {} is on the third: move the topic beside it \
             or higher up",
            path(&above)
        )),
        Some("topics_three_levels") => rule(format!(
            "topics go at most three levels deep, and the topics under {} would go deeper under \
             {}: move it higher up",
            path(&ancestors(db, Some(id)).await?),
            path(&above)
        )),
        _ => {
            let names: Json<PerLanguage> =
                sqlx::query_scalar("SELECT names FROM topics WHERE id = $1")
                    .bind(id)
                    .fetch_one(db)
                    .await?;
            refused(db, e, parent, &names.0).await
        }
    }
}

/// The topic `id` and the topics above it, from it up to the top of the list, each with its
/// English name; none when there is no such topic or `id` is none. Walking up stops past three
/// levels, so that it ends even on a list the database would refuse.
async fn ancestors(db: &PgPool, id: Option<Uuid>) -> Result<Vec<(Uuid, String)>> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE up (id, parent_id, name, depth) AS (
             SELECT id, parent_id, names ->> 'en', 0 FROM topics WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id, t.names ->> 'en', u.depth + 1
             FROM topics t JOIN up u ON t.id = u.parent_id WHERE u.depth < 3
         )
         SELECT id, name FROM up ORDER BY depth",
    )
    .bind(id)
    .fetch_all(db)
    .await?)
}

/// The English path of the topic whose `ancestors` these are, such as Account › Unlock.
fn path(ancestors: &[(Uuid, String)]) -> String {
    ancestors
        .iter()
        .rev()
        .map(|(_, name)| name.as_str())
        .collect::<Vec<_>>()
        .join(PATH_SEPARATOR)
}

/// Marks a topic as seen by requesters or not; one hidden from them hides the topics under it,
/// whatever their own mark, which comes back into force when it is seen again.
pub async fn set_seen_by_requesters(db: &PgPool, id: Uuid, seen: bool) -> Result<()> {
    let updated = sqlx::query("UPDATE topics SET seen_by_requesters = $2 WHERE id = $1")
        .bind(id)
        .bind(seen)
        .execute(db)
        .await;
    match refuse_if_crossed(updated)? {
        Ok(done) if done.rows_affected() == 0 => Err(Error::NotFound("topic")),
        Ok(_) => Ok(()),
        Err(e) => Err(sqlx::Error::Database(e).into()),
    }
}

/// Retires a topic and the topics under it, which the database retires with it: they stay on the
/// tickets that have them and are given to no other. Nothing is deleted.
pub async fn retire(db: &PgPool, id: Uuid) -> Result<()> {
    let retired =
        sqlx::query("UPDATE topics SET retired_at = now() WHERE id = $1 AND retired_at IS NULL")
            .bind(id)
            .execute(db)
            .await;
    match refuse_if_crossed(retired)? {
        Ok(done) if done.rows_affected() == 0 => {
            unchanged(db, id, "the topic is already retired").await
        }
        Ok(_) => Ok(()),
        Err(e) => Err(sqlx::Error::Database(e).into()),
    }
}

/// Brings a retired topic back, where it was, under a topic that is not retired or at the top; the
/// topics under it stay retired, each to be brought back on its own.
pub async fn bring_back(db: &PgPool, id: Uuid) -> Result<()> {
    let brought_back =
        sqlx::query("UPDATE topics SET retired_at = NULL WHERE id = $1 AND retired_at IS NOT NULL")
            .bind(id)
            .execute(db)
            .await;
    match refuse_if_crossed(brought_back)? {
        Ok(done) if done.rows_affected() == 0 => {
            unchanged(db, id, "the topic is not retired").await
        }
        Ok(_) => Ok(()),
        Err(e) if e.constraint() == Some("topics_not_under_retired") => {
            let chain = ancestors(db, Some(id)).await?;
            rule(format!(
                "the topic above it, {}, is retired: bring that one back first, or move the topic \
                 under one that is not retired",
                path(chain.get(1..).unwrap_or_default())
            ))
        }
        Err(e) => Err(sqlx::Error::Database(e).into()),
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

/// A language of the product by its English name, for the sentences of refusals.
fn language_name(language: &str) -> &str {
    match language {
        "en" => "English",
        "it" => "Italian",
        other => other,
    }
}

/// The database's refusal `e` of a write of `names` under `parent`, turned into a rule: the
/// database decides, so that two agents naming topics at once cannot both succeed.
async fn refused<T>(
    db: &PgPool,
    e: Box<dyn DatabaseError>,
    parent: Option<Uuid>,
    names: &PerLanguage,
) -> Result<T> {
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
    Ok(path(&ancestors(db, id).await?))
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
        // Runs `sql` on the topic `$1`.
        let on = |sql: &'static str, id: Uuid| {
            let db = db.clone();
            async move { sqlx::query(sql).bind(id).execute(&db).await.map(|_| ()) }
        };
        let retire = "UPDATE topics SET retired_at = now() WHERE id = $1";
        let bring_back = "UPDATE topics SET retired_at = NULL WHERE id = $1";
        let put_under = |id: Uuid, parent: Uuid| {
            let db = db.clone();
            async move {
                sqlx::query("UPDATE topics SET parent_id = $2 WHERE id = $1")
                    .bind(id)
                    .bind(parent)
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

        on(retire, software).await.unwrap();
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
            put_under(mail, installation).await.is_err(),
            "a topic put under a retired one"
        );
        assert!(
            on(bring_back, installation).await.is_err(),
            "a topic brought back under a retired one"
        );
        on(bring_back, software)
            .await
            .expect("a topic brought back at the top");
        assert_eq!(
            retired_at(installation).await,
            Some(when),
            "a topic under one brought back stays retired"
        );
    }

    /// A write stopped because it crossed another change of the list is refused with a sentence
    /// asking to try again, rather than as an internal error: two writes that each hold a topic
    /// the other one waits for, which the database ends as a deadlock.
    #[sqlx::test]
    async fn a_write_that_crossed_another_is_refused_to_be_tried_again(db: PgPool) {
        let mut ids = Vec::new();
        for name in ["Mail", "Printing"] {
            ids.push(
                create(&db, None, &names(&[("en", name), ("it", name)]))
                    .await
                    .unwrap(),
            );
        }
        let (mut first, mut second) = (db.begin().await.unwrap(), db.begin().await.unwrap());
        let touch = "UPDATE topics SET seen_by_requesters = false WHERE id = $1";
        for (tx, id) in [(&mut first, ids[0]), (&mut second, ids[1])] {
            sqlx::query(touch)
                .bind(id)
                .execute(&mut **tx)
                .await
                .unwrap();
        }

        let cross = |mut tx: sqlx::Transaction<'static, sqlx::Postgres>, id: Uuid| async move {
            let written = sqlx::query(touch).bind(id).execute(&mut *tx).await;
            // The write stopped keeps its locks until its transaction ends: end it, so that the
            // other one goes on.
            tx.rollback().await.unwrap();
            written
        };
        let (one, other) = tokio::join!(cross(first, ids[1]), cross(second, ids[0]));
        let stopped = if one.is_err() { one } else { other };
        let refused = match refuse_if_crossed(stopped) {
            Err(Error::Rule(why)) => why,
            other => panic!("not refused as crossed: {other:?}"),
        };
        assert_eq!(
            refused,
            "the topics changed meanwhile: reload them and try again"
        );
    }
}
