//! Whether a calling tool is the Remote-Computer-Admin that Remote-Computer
//! takes administration from.
//!
//! The rules:
//!
//! 1. **One admin is trusted, by its digest, written here:**
//!    [`ADMIN_DIGEST`], the image a release of Remote-Computer-Admin
//!    published. The admin is released first, its digest is written here,
//!    then Remote-Computer is released.
//! 2. **Where none is written**, every admin request is refused, saying so.

use crate::failure::{Failure, refused};

/// The digest of Remote-Computer-Admin 1.0.0, as released: rule 1.
pub const ADMIN_DIGEST: Option<&str> = Some("sha256:4950914baaccb41440652ae0f2d577a370586af8510feec410d0adcf99315dd2");

/// `Ok` where `digest` is the trusted admin's; refused where it is not, or
/// where none is trusted (rule 2).
pub fn admin(digest: &str) -> Result<(), Failure> {
    trusted(ADMIN_DIGEST, digest)
}

/// `Ok` where `digest` is `trusted`.
fn trusted(trusted: Option<&str>, digest: &str) -> Result<(), Failure> {
    match trusted {
        Some(trusted) if trusted == digest => Ok(()),
        Some(_) => Err(refused!("only Remote-Computer-Admin, as released, may administer Remote-Computer, and the image {digest} is not it")),
        None => Err(refused!("this Remote-Computer trusts no Remote-Computer-Admin yet, so nothing may administer it")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_digest_written_is_trusted() {
        let written = format!("sha256:{}", "a1".repeat(32));
        assert!(trusted(Some(&written), &written).is_ok());
        assert!(matches!(trusted(Some(&written), &format!("sha256:{}", "b2".repeat(32))), Err(Failure::Refused(_))));
        assert!(matches!(trusted(None, &written), Err(Failure::Refused(_))));
    }
}
