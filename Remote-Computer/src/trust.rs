//! Whether an image is a published Remote-Computer-Admin: the only tool
//! Remote-Computer takes administration from.
//!
//! The rules:
//!
//! 1. **An image is trusted when the registry serves its digest** as a
//!    manifest of `diverge/remote-computer-admin`. Only that repository's
//!    publisher puts images there.
//! 2. **A digest found is kept** for the container's life; one not found is
//!    asked again next time, since it may be published since.
//! 3. A digest that is not `sha256:` and 64 hex digits is never asked.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::failure::{Failure, refused};

/// Where the admin tool's images are published.
pub const REPOSITORY: &str = "https://registry.diverge.network/v2/diverge/remote-computer-admin/manifests";

/// What the registry is asked to answer with: any image, one platform's or
/// several's.
const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

/// The digests found published.
#[derive(Default)]
pub struct Trust {
    found: Mutex<HashSet<String>>,
    http: reqwest::Client,
}

/// Whether `digest` is one the registry may be asked of: rule 3.
fn well_formed(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

impl Trust {
    /// `Ok` where `digest` is a published Remote-Computer-Admin (rule 1);
    /// refused where it is not; a failure where the registry could not
    /// say.
    pub async fn admin(&self, digest: &str) -> Result<(), Failure> {
        let untrusted = || refused!("only a published Remote-Computer-Admin may administer Remote-Computer, and the image {digest} is not one");
        if !well_formed(digest) {
            return Err(untrusted());
        }
        if self.found.lock().is_ok_and(|found| found.contains(digest)) {
            return Ok(());
        }
        let answer = self.http.head(format!("{REPOSITORY}/{digest}")).header(reqwest::header::ACCEPT, ACCEPT).send().await.map_err(|error| Failure::Daemon(format!("the registry could not be asked: {error}")))?;
        match answer.status().as_u16() {
            200 => {
                if let Ok(mut found) = self.found.lock() {
                    found.insert(digest.to_string());
                }
                Ok(())
            }
            401 | 403 | 404 => Err(untrusted()),
            status => Err(Failure::Daemon(format!("the registry answered {status}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sha256_digest_is_asked() {
        assert!(well_formed(&format!("sha256:{}", "a1".repeat(32))));
        assert!(!well_formed(&format!("sha256:{}", "A1".repeat(32))));
        assert!(!well_formed("sha256:abc"));
        assert!(!well_formed(&format!("sha512:{}", "a1".repeat(32))));
        assert!(!well_formed(&format!("sha256:{}/../x", "a1".repeat(32))));
    }

    #[tokio::test]
    async fn a_malformed_digest_is_refused_without_asking() {
        assert!(matches!(Trust::default().admin("sha256:../../x").await, Err(Failure::Refused(_))));
    }
}
