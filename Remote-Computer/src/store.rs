//! What Remote-Computer keeps, in its template's compartment, schema
//! `remote_computer`: the computers, who may use each, and the admin trusted.
//!
//! The rules:
//!
//! 1. **A computer is its name and its key's hash.** The key itself is
//!    never kept: it is said once, when the computer is added, and a link
//!    is known by the hash of the key it presents. Names are unique.
//! 2. **What its link last said of it** (its hello) and when it was last
//!    seen are kept beside it.
//! 3. **Who may use it** is a list of users, each by the name
//!    [`User::named`] gives, beside the user itself. A computer removed
//!    takes its list with it.
//! 4. **The admin trusted** is kept by its version and digest, once looked
//!    up ([`trust`](crate::trust)).

use chrono::{DateTime, Utc};
use diverge_sdk::container_proxy::inside::{Client, Scope};
use remote_computer_protocol::Hello;
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::OnceCell;

use crate::caller::User;
use crate::failure::{Failure, refused};

/// The schema, made when the pool is.
const DDL: &str = "
CREATE SCHEMA IF NOT EXISTS remote_computer;
CREATE TABLE IF NOT EXISTS remote_computer.computers (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 60),
    key_hash   TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen  TIMESTAMPTZ,
    hello      JSONB
);
CREATE TABLE IF NOT EXISTS remote_computer.allowed (
    computer_id BIGINT NOT NULL REFERENCES remote_computer.computers (id) ON DELETE CASCADE,
    user_name   TEXT NOT NULL,
    user_value  JSONB NOT NULL,
    PRIMARY KEY (computer_id, user_name)
);
CREATE TABLE IF NOT EXISTS remote_computer.trusted (
    version TEXT PRIMARY KEY,
    digest  TEXT NOT NULL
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

/// A key's hash, as kept: rule 1.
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

/// The computers `user` may use.
pub async fn computers_of(pool: &PgPool, user: &User) -> Result<Vec<Computer>, Failure> {
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM remote_computer.computers c WHERE EXISTS (SELECT 1 FROM remote_computer.allowed a WHERE a.computer_id = c.id AND a.user_name = $1) ORDER BY name"
    )))
    .bind(user.named())
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(computer).collect())
}

/// The computer named `name`, if `user` may use it; else why not, saying
/// nothing of a computer they may not use.
pub async fn usable(pool: &PgPool, user: &User, name: &str) -> Result<i64, Failure> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT c.id FROM remote_computer.computers c JOIN remote_computer.allowed a ON a.computer_id = c.id AND a.user_name = $2 WHERE c.name = $1",
    )
    .bind(name)
    .bind(user.named())
    .fetch_optional(pool)
    .await?;
    id.ok_or_else(|| refused!("there is no computer {name:?} you may use; `list_computers` says which you may"))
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

/// A computer added: its key, said this once (rule 1).
pub async fn add(pool: &PgPool, name: &str) -> Result<(Computer, String), Failure> {
    let name = checked(name)?;
    let key = key()?;
    let row = sqlx::query_as(sqlx::AssertSqlSafe(format!("INSERT INTO remote_computer.computers (name, key_hash) VALUES ($1, $2) RETURNING {COLUMNS}")))
        .bind(name)
        .bind(hash(&key))
        .fetch_one(pool)
        .await
        .map_err(|error| taken(error, name))?;
    Ok((computer(row), key))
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

/// `user` may use the computer named `name`.
pub async fn allow(pool: &PgPool, name: &str, user: &User) -> Result<(), Failure> {
    let id = named(pool, name).await?;
    sqlx::query("INSERT INTO remote_computer.allowed (computer_id, user_name, user_value) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(id)
        .bind(user.named())
        .bind(sqlx::types::Json(user))
        .execute(pool)
        .await?;
    Ok(())
}

/// `user` may no longer use the computer named `name`.
pub async fn disallow(pool: &PgPool, name: &str, user: &User) -> Result<(), Failure> {
    let id = named(pool, name).await?;
    sqlx::query("DELETE FROM remote_computer.allowed WHERE computer_id = $1 AND user_name = $2").bind(id).bind(user.named()).execute(pool).await?;
    Ok(())
}

/// Who may use the computer of `id`.
pub async fn allowed(pool: &PgPool, id: i64) -> Result<Vec<User>, Failure> {
    let users: Vec<sqlx::types::Json<User>> = sqlx::query_scalar("SELECT user_value FROM remote_computer.allowed WHERE computer_id = $1 ORDER BY user_name").bind(id).fetch_all(pool).await?;
    Ok(users.into_iter().map(|user| user.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_random_and_only_its_hash_is_kept() {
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
