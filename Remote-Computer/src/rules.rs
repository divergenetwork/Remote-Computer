//! Who may use a computer: its rules.
//!
//! The rules:
//!
//! 1. **A computer has two lists of rules**, one that permits and one that
//!    forbids. Each rule names who it is for: every agent, the agents with
//!    a tag, or one agent. "Every" is for the permit list alone. An agent
//!    is one of this civilization's that has Remote-Computer.
//! 2. **The forbid list is applied first**: a user any of its rules names
//!    may not use the computer, whatever the permit list says.
//! 3. **Otherwise a user may use the computer** when any rule of its allow
//!    list names them. With no rule naming them, they may not.
//! 4. **A tag is the agent's own**, as the civilization has it when the
//!    rules are applied.

use serde::{Deserialize, Serialize};

use crate::caller::User;

/// Which list a rule is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Permit,
    Forbid,
}

impl List {
    /// The list, as the store has it.
    pub fn as_str(self) -> &'static str {
        match self {
            List::Permit => "permit",
            List::Forbid => "forbid",
        }
    }

    /// The list the store names.
    pub fn from_str(name: &str) -> Option<List> {
        match name {
            "permit" => Some(List::Permit),
            "forbid" => Some(List::Forbid),
            _ => None,
        }
    }
}

/// Who a rule is for: rule 1.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// Every agent.
    AllAgents,
    /// The agents with this tag.
    AgentsTagged(String),
    /// One agent, by its template and its index.
    Agent { template: String, index: i64 },
}

impl Who {
    /// The one user it names, where it names one.
    pub fn user(&self) -> Option<User> {
        match self {
            Who::Agent { template, index } => Some(User::Agent { template: template.clone(), index: *index }),
            _ => None,
        }
    }

    /// Whether it is for everyone of a kind: for the permit list alone.
    pub fn everyone(&self) -> bool {
        matches!(self, Who::AllAgents)
    }

    /// Whether it names `user`, whose tags are `tags`.
    pub fn names(&self, user: &User, tags: &[String]) -> bool {
        match (self, user) {
            (Who::AllAgents, User::Agent { .. }) => true,
            (Who::AgentsTagged(tag), User::Agent { .. }) => tags.contains(tag),
            (Who::Agent { .. }, _) => self.user().as_ref() == Some(user),
        }
    }

    /// Whether its naming `user` turns on `user`'s tags.
    fn by_tag(&self, user: &User) -> bool {
        matches!((self, user), (Who::AgentsTagged(_), User::Agent { .. }))
    }

    /// Its name in the store: the same rule is always the same name.
    pub fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// A computer's rules.
pub type Rules = Vec<(List, Who)>;

/// Whether applying `rules` to `user` needs `user`'s tags (rule 4): asked
/// first, so the civilization is asked for them only when they matter.
pub fn needs_tags(rules: &Rules, user: &User) -> bool {
    rules.iter().any(|(_, who)| who.by_tag(user))
}

/// Whether `user`, whose tags are `tags`, may use a computer of `rules`:
/// rules 2 and 3.
pub fn may(rules: &Rules, user: &User, tags: &[String]) -> bool {
    let named = |list: List| rules.iter().any(|(of, who)| *of == list && who.names(user, tags));
    !named(List::Forbid) && named(List::Permit)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn agent(index: i64) -> User {
        User::Agent { template: "t".into(), index }
    }

    #[test]
    fn a_rule_reads_as_it_is_written() {
        for (who, written) in [
            (Who::AllAgents, json!("all_agents")),
            (Who::AgentsTagged("team".into()), json!({"agents_tagged": "team"})),
            (Who::Agent { template: "t".into(), index: 2 }, json!({"agent": {"template": "t", "index": 2}})),
        ] {
            assert_eq!(serde_json::to_value(&who).expect("written"), written);
            assert_eq!(serde_json::from_value::<Who>(written).expect("read"), who);
        }
    }

    #[test]
    fn all_agents_but_one() {
        let rules = vec![(List::Permit, Who::AllAgents), (List::Forbid, Who::Agent { template: "t".into(), index: 1 })];
        assert!(may(&rules, &agent(0), &[]));
        assert!(!may(&rules, &agent(1), &[]));
    }

    #[test]
    fn a_tag_is_the_agents_own() {
        let rules = vec![(List::Permit, Who::AgentsTagged("team".into())), (List::Forbid, Who::AgentsTagged("away".into()))];
        let team = ["team".to_string()];
        assert!(may(&rules, &agent(0), &team));
        assert!(!may(&rules, &agent(0), &[]));
        assert!(!may(&rules, &agent(0), &["team".to_string(), "away".to_string()]), "the forbid list wins");
        assert!(needs_tags(&rules, &agent(0)));
        assert!(!needs_tags(&vec![(List::Permit, Who::AllAgents)], &agent(0)));
    }

    #[test]
    fn no_rule_is_no_one() {
        assert!(!may(&Vec::new(), &agent(0), &[]));
    }
}
