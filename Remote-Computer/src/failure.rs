//! Why a call did not do what it was asked.

use std::fmt;

/// A failure, said to the caller in its own words.
#[derive(Debug)]
pub enum Failure {
    /// Remote-Computer has not been registered yet.
    Unregistered,
    /// The call carried no caller Remote-Computer serves.
    Caller(String),
    /// The parameters are not what the tool takes.
    Parameters(String),
    /// What was asked may not be had, and why.
    Refused(String),
    /// The computer's link is not connected.
    Offline(String),
    /// The authorizer refused what Remote-Computer asked of the
    /// civilization: what that was, and what it said, if anything. It is
    /// not asked again.
    Unauthorized(&'static str, Option<String>),
    /// The civilization could not be reached, or answered with an error, or
    /// the authorizer gave no answer.
    Civilization(String),
    /// The store could not be reached, or refused a statement.
    Store(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Unregistered => f.write_str("Remote-Computer has not been registered yet"),
            Failure::Caller(why) => write!(f, "Remote-Computer could not tell who is calling: {why}"),
            Failure::Parameters(why) => write!(f, "the parameters are not what this tool takes: {why}"),
            Failure::Refused(why) | Failure::Offline(why) => f.write_str(why),
            Failure::Unauthorized(what, None) => write!(f, "this Remote-Computer is not authorized to {what}"),
            Failure::Unauthorized(what, Some(why)) => write!(f, "this Remote-Computer is not authorized to {what}: {why}"),
            Failure::Civilization(why) => write!(f, "the civilization: {why}"),
            Failure::Store(why) => write!(f, "the store: {why}"),
        }
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Failure {
        Failure::Store(error.to_string())
    }
}

/// A [`Failure::Refused`], in words made with `format!`.
macro_rules! refused {
    ($($said:tt)*) => {
        $crate::failure::Failure::Refused(format!($($said)*))
    };
}

pub(crate) use refused;
