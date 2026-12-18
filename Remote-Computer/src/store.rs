//! What Remote-Computer keeps, in its template's compartment, schema
//! `remote_computer`: the computers, and who may use each.
//!
//! The rules:
//!
//! 1. **A computer is its name, its key, and who added it.** A link is known
//!    by the hash of the key it presents. The key is kept for the request
//!    that asks for the link to be started ([`asked`](crate::asked)), and
//!    is never listed. Names are unique.
//! 2. **What its link last said of it** (its hello) and when it was last
//!    seen are kept beside it: when the link connected, and again when it
//!    ended.
//! 3. **Each user's shell channels** on it: each one's working directory and
//!    environment ([`channels`](crate::channels)).
//! 4. **Who may use it** is its rules ([`rules`](crate::rules)): each a
//!    list, permit or forbid, and who it is for, kept by its
//!    [`Who::key`]. A rule is in one list at most, once: put in one list,
//!    it is taken out of the other. A computer removed takes its
//!    rules with it.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use diverge_sdk::container_proxy::inside::{Client, Scope};
use remote_computer_protocol::{Environment, Hello};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::OnceCell;

use crate::caller::User;
use crate::rules::{List, Rules, Who};
use crate::failure::{Failure, refused};

/// The schema, made when the pool is.
const DDL: &str = "
CREATE SCHEMA IF NOT EXISTS remote_computer;
CREATE TABLE IF NOT EXISTS remote_computer.computers (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 60),
    key_hash   TEXT NOT NULL UNIQUE,
    key        TEXT NOT NULL,
    added_by   JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen  TIMESTAMPTZ,
    hello      JSONB
);
CREATE TABLE IF NOT EXISTS remote_computer.rules (
    computer_id BIGINT NOT NULL REFERENCES remote_computer.computers (id) ON DELETE CASCADE,
    list        TEXT NOT NULL CHECK (list IN ('permit', 'forbid')),
    who_key     TEXT NOT NULL,
    who         JSONB NOT NULL,
    PRIMARY KEY (computer_id, list, who_key)
);
CREATE TABLE IF NOT EXISTS remote_computer.channels (
    computer_id BIGINT NOT NULL REFERENCES remote_computer.computers (id) ON DELETE CASCADE,
    user_name   TEXT NOT NULL,
    channel     INTEGER NOT NULL,
    directory   TEXT,
    environment JSONB NOT NULL DEFAULT '{}',
    PRIMARY KEY (computer_id, user_name, channel)
);
";

/// The longest a computer's name is, in characters.
pub const NAME_MAX: usize = 60;

/// The pool, made, and the schema with it, on first use.
#[derive(Default)]
pub struct Store {
    pool: OnceCell<PgPool>,
}

impl Store {
    /// The pool, as the compartment's owner.
    pub async fn pool(&self, client: &Client) -> Result<&PgPool, Failure> {
        self.pool
            .get_or_try_init(|| async {
                let pool = PgPoolOptions::new().max_connections(8).connect(&client.postgres_url(Scope::Template)).await?;
                sqlx::raw_sql(DDL).execute(&pool).await?;
                Ok::<_, sqlx::Error>(pool)
            })
            .await
            .map_err(Failure::from)
    }
}

/// A computer, as the store has it.
#[derive(Debug, Clone, Serialize)]
pub struct Computer {
    #[serde(skip)]
    pub id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_seen: Option<DateTime<Utc>>,
    /// What its link last said of it.
    pub hello: Option<Hello>,
}

/// A fresh key: 32 random bytes, as hex.
pub fn key() -> Result<String, Failure> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| Failure::Store(format!("no key could be made: {error}")))?;
    Ok(hex::encode(bytes))
}

/// A key's hash, by which a link is known: rule 1.
pub fn hash(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

/// A computer's row: [`COLUMNS`].
type Row = (i64, String, DateTime<Utc>, Option<DateTime<Utc>>, Option<sqlx::types::Json<Hello>>);

fn computer(row: Row) -> Computer {
    let (id, name, created_at, last_seen, hello) = row;
    Computer { id, name, created_at, last_seen, hello: hello.map(|hello| hello.0) }
}

const COLUMNS: &str = "id, name, created_at, last_seen, hello";

/// Every computer.
pub async fn computers(pool: &PgPool) -> Result<Vec<Computer>, Failure> {
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM remote_computer.computers ORDER BY name"))).fetch_all(pool).await?;
    Ok(rows.into_iter().map(computer).collect())
}

/// The computer named `name`, if there is one.
pub async fn named_computer(pool: &PgPool, name: &str) -> Result<Option<Computer>, Failure> {
    let row = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM remote_computer.computers WHERE name = $1"))).bind(name).fetch_optional(pool).await?;
    Ok(row.map(computer))
}

/// Every computer's rules, by the computer's id: rule 3.
pub async fn rules(pool: &PgPool) -> Result<HashMap<i64, Rules>, Failure> {
    let rows: Vec<(i64, String, sqlx::types::Json<Who>)> = sqlx::query_as("SELECT computer_id, list, who FROM remote_computer.rules ORDER BY computer_id, list, who_key").fetch_all(pool).await?;
    let mut rules: HashMap<i64, Rules> = HashMap::new();
    for (id, list, who) in rows {
        if let Some(list) = List::from_str(&list) {
            rules.entry(id).or_default().push((list, who.0));
        }
    }
    Ok(rules)
}

/// One computer's rules: rule 3.
pub async fn rules_of(pool: &PgPool, id: i64) -> Result<Rules, Failure> {
    Ok(rules(pool).await?.remove(&id).unwrap_or_default())
}

/// The computer a key is of: rule 1.
pub async fn by_key(pool: &PgPool, key: &str) -> Result<Option<i64>, Failure> {
    Ok(sqlx::query_scalar("SELECT id FROM remote_computer.computers WHERE key_hash = $1").bind(hash(key)).fetch_optional(pool).await?)
}

/// What a computer's link said of it, now: rule 2.
pub async fn seen(pool: &PgPool, id: i64, hello: &Hello) -> Result<(), Failure> {
    sqlx::query("UPDATE remote_computer.computers SET last_seen = now(), hello = $2 WHERE id = $1").bind(id).bind(sqlx::types::Json(hello)).execute(pool).await?;
    Ok(())
}

/// A name, checked: 1 to [`NAME_MAX`] characters, none of them a control.
fn checked(name: &str) -> Result<&str, Failure> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(refused!("a computer's name is 1 to {NAME_MAX} characters, none of them a control character"));
    }
    Ok(name)
}

fn taken(error: sqlx::Error, name: &str) -> Failure {
    match &error {
        sqlx::Error::Database(database) if database.is_unique_violation() => refused!("there is a computer named {name:?} already"),
        _ => Failure::from(error),
    }
}

/// A computer added by `added_by`: it, and its key (rule 1).
pub async fn add(pool: &PgPool, name: &str, added_by: &User) -> Result<(Computer, String), Failure> {
    let name = checked(name)?;
    let key = key()?;
    let row = sqlx::query_as(sqlx::AssertSqlSafe(format!("INSERT INTO remote_computer.computers (name, key_hash, key, added_by) VALUES ($1, $2, $3, $4) RETURNING {COLUMNS}")))
        .bind(name)
        .bind(hash(&key))
        .bind(&key)
        .bind(sqlx::types::Json(added_by))
        .fetch_one(pool)
        .await
        .map_err(|error| taken(error, name))?;
    Ok((computer(row), key))
}

/// A computer as the request for its link has it ([`asked`](crate::asked)):
/// its name, its key, who added it, when, and when its link was last seen,
/// if ever.
#[derive(Debug, Clone)]
pub struct Unlinked {
    pub id: i64,
    pub name: String,
    pub key: String,
    pub added_by: User,
    pub created_at: DateTime<Utc>,
    pub last_seen: Option<DateTime<Utc>>,
}

/// An [`Unlinked`]'s row.
type UnlinkedRow = (i64, String, String, sqlx::types::Json<User>, DateTime<Utc>, Option<DateTime<Utc>>);

/// Every computer, as its request has it.
pub async fn unlinked(pool: &PgPool) -> Result<Vec<Unlinked>, Failure> {
    let rows: Vec<UnlinkedRow> =
        sqlx::query_as("SELECT id, name, key, added_by, created_at, last_seen FROM remote_computer.computers ORDER BY id").fetch_all(pool).await?;
    Ok(rows.into_iter().map(|(id, name, key, added_by, created_at, last_seen)| Unlinked { id, name, key, added_by: added_by.0, created_at, last_seen }).collect())
}

/// The id of the computer named `name`, which must be.
async fn named(pool: &PgPool, name: &str) -> Result<i64, Failure> {
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM remote_computer.computers WHERE name = $1").bind(name).fetch_optional(pool).await?;
    id.ok_or_else(|| refused!("there is no computer {name:?}"))
}

/// A computer renamed.
pub async fn rename(pool: &PgPool, name: &str, to: &str) -> Result<(), Failure> {
    let id = named(pool, name).await?;
    let to = checked(to)?;
    sqlx::query("UPDATE remote_computer.computers SET name = $2 WHERE id = $1").bind(id).bind(to).execute(pool).await.map_err(|error| taken(error, to))?;
    Ok(())
}

/// A computer removed, and who may use it with it (rule 3); its id, for its
/// link to be closed.
pub async fn remove(pool: &PgPool, name: &str) -> Result<i64, Failure> {
    let id = named(pool, name).await?;
    sqlx::query("DELETE FROM remote_computer.computers WHERE id = $1").bind(id).execute(pool).await?;
    Ok(id)
}

/// A rule put in a list of the computer named `name`, and taken out of
/// the other list where it is there: rule 3. A rule already in the list
/// stays as it is.
pub async fn add_rule(pool: &PgPool, name: &str, list: List, who: &Who) -> Result<(), Failure> {
    if list == List::Forbid && matches!(who, Who::AllAgents | Who::AllAccounts) {
        return Err(refused!("forbid takes tags, agents and accounts: to let no agent or no account use {name:?}, leave them out of its permit list"));
    }
    let id = named(pool, name).await?;
    let mut transaction = pool.begin().await?;
    sqlx::query("DELETE FROM remote_computer.rules WHERE computer_id = $1 AND list <> $2 AND who_key = $3").bind(id).bind(list.as_str()).bind(who.key()).execute(&mut *transaction).await?;
    sqlx::query("INSERT INTO remote_computer.rules (computer_id, list, who_key, who) VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING")
        .bind(id)
        .bind(list.as_str())
        .bind(who.key())
        .bind(sqlx::types::Json(who))
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}

/// A rule taken out of a list of the computer named `name`; refused where
/// it is not in it.
pub async fn clear_rule(pool: &PgPool, name: &str, list: List, who: &Who) -> Result<(), Failure> {
    let id = named(pool, name).await?;
    let removed = sqlx::query("DELETE FROM remote_computer.rules WHERE computer_id = $1 AND list = $2 AND who_key = $3").bind(id).bind(list.as_str()).bind(who.key()).execute(pool).await?;
    if removed.rows_affected() == 0 {
        return Err(refused!("the {} list of {name:?} has no such rule", list.as_str()));
    }
    Ok(())
}

/// A channel's working directory and environment: none and nothing, for
/// a channel never used.
pub async fn channel(pool: &PgPool, computer: i64, user: &User, channel: u16) -> Result<(Option<String>, Environment), Failure> {
    let row: Option<(Option<String>, sqlx::types::Json<Environment>)> =
        sqlx::query_as("SELECT directory, environment FROM remote_computer.channels WHERE computer_id = $1 AND user_name = $2 AND channel = $3").bind(computer).bind(user.named()).bind(i32::from(channel)).fetch_optional(pool).await?;
    Ok(row.map(|(directory, environment)| (directory, environment.0)).unwrap_or_default())
}

/// A channel's working directory and environment, kept for its next command.
pub async fn keep_channel(pool: &PgPool, computer: i64, user: &User, channel: u16, directory: &str, environment: &Environment) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO remote_computer.channels (computer_id, user_name, channel, directory, environment) VALUES ($1, $2, $3, $4, $5)          ON CONFLICT (computer_id, user_name, channel) DO UPDATE SET directory = EXCLUDED.directory, environment = EXCLUDED.environment",
    )
    .bind(computer)
    .bind(user.named())
    .bind(i32::from(channel))
    .bind(directory)
    .bind(sqlx::types::Json(environment))
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_random_and_known_by_its_hash() {
        let (one, two) = (key().expect("a key"), key().expect("a key"));
        assert_eq!(one.len(), 64);
        assert_ne!(one, two);
        assert_eq!(hash(&one), hash(&one));
        assert_ne!(hash(&one), one);
        assert_eq!(hash(&one).len(), 64);
    }

    #[test]
    fn a_name_is_one_to_sixty_plain_characters() {
        assert_eq!(checked("  desk  ").expect("a name"), "desk");
        assert!(checked("").is_err());
        assert!(checked(&"x".repeat(61)).is_err());
        assert!(checked("a\tb").is_err());
        assert!(checked(&"é".repeat(60)).is_ok());
    }
}
