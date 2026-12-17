//! Whether a calling tool is the Remote-Computer-Admin that Remote-Computer
//! takes administration from.
//!
//! The rules:
//!
//! 1. **One admin is trusted: [`ADMIN_VERSION`] of
//!    `diverge/remote-computer-admin`**, by its digest. Only that
//!    repository's publisher puts images there.
//! 2. **The digest is looked up once**, by the version's tag at the
//!    registry, and kept in the store. From then on the kept digest is the
//!    only one trusted, and the registry is never asked again, so a tag
//!    moved later changes nothing.
//! 3. **Before the version is published**, nothing is kept and every admin
//!    request is refused, saying so.

use sqlx::PgPool;
use tokio::sync::Mutex;

use crate::failure::{Failure, refused};

/// The admin's repository at the registry.
const REPOSITORY: &str = "https://registry.diverge.network/v2/diverge/remote-computer-admin/manifests";

/// The admin's version trusted: rule 1.
pub const ADMIN_VERSION: &str = "1.0.0";

/// What the registry is asked to answer with: the image as it was
/// released, one platform's or several's.
const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

/// The trusted digest, once known.
#[derive(Default)]
pub struct Trust {
    digest: Mutex<Option<String>>,
    http: reqwest::Client,
}

impl Trust {
    /// `Ok` where `digest` is the trusted admin's (rule 1); refused where it
    /// is not, or where none is trusted yet (rule 3).
    pub async fn admin(&self, pool: &PgPool, digest: &str) -> Result<(), Failure> {
        let trusted = self.trusted(pool).await?;
        if digest == trusted {
            Ok(())
        } else {
            Err(refused!("only Remote-Computer-Admin {ADMIN_VERSION}, as released, may administer Remote-Computer, and the image {digest} is not it"))
        }
    }

    /// The trusted digest: held, else kept in the store, else looked up and
    /// kept (rule 2).
    async fn trusted(&self, pool: &PgPool) -> Result<String, Failure> {
        let mut held = self.digest.lock().await;
        if let Some(digest) = held.as_ref() {
            return Ok(digest.clone());
        }
        let kept: Option<String> = sqlx::query_scalar("SELECT digest FROM remote_computer.trusted WHERE version = $1").bind(ADMIN_VERSION).fetch_optional(pool).await?;
        let digest = match kept {
            Some(digest) => digest,
            None => {
                let digest = self.looked_up().await?;
                // Of two lookups at once, the first kept wins.
                sqlx::query("INSERT INTO remote_computer.trusted (version, digest) VALUES ($1, $2) ON CONFLICT (version) DO NOTHING").bind(ADMIN_VERSION).bind(&digest).execute(pool).await?;
                sqlx::query_scalar("SELECT digest FROM remote_computer.trusted WHERE version = $1").bind(ADMIN_VERSION).fetch_one(pool).await?
            }
        };
        *held = Some(digest.clone());
        Ok(digest)
    }

    /// The digest the registry's tag of [`ADMIN_VERSION`] names.
    async fn looked_up(&self) -> Result<String, Failure> {
        let answer = self
            .http
            .head(format!("{REPOSITORY}/{ADMIN_VERSION}"))
            .header(reqwest::header::ACCEPT, ACCEPT)
            .send()
            .await
            .map_err(|error| Failure::Daemon(format!("the registry could not be asked for Remote-Computer-Admin {ADMIN_VERSION}: {error}")))?;
        match answer.status().as_u16() {
            200 => {}
            401 | 404 => return Err(refused!("Remote-Computer-Admin {ADMIN_VERSION} is not published yet, so nothing may administer Remote-Computer")),
            status => return Err(Failure::Daemon(format!("the registry answered {status} for Remote-Computer-Admin {ADMIN_VERSION}"))),
        }
        let digest = answer.headers().get("docker-content-digest").and_then(|value| value.to_str().ok()).unwrap_or_default();
        if well_formed(digest) {
            Ok(digest.to_string())
        } else {
            Err(Failure::Daemon(format!("the registry named no digest for Remote-Computer-Admin {ADMIN_VERSION}")))
        }
    }
}

/// Whether `digest` is `sha256:` and 64 lowercase hex digits.
fn well_formed(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sha256_digest_is_taken() {
        assert!(well_formed(&format!("sha256:{}", "a1".repeat(32))));
        assert!(!well_formed(&format!("sha256:{}", "A1".repeat(32))));
        assert!(!well_formed("sha256:abc"));
        assert!(!well_formed(""));
    }
}
