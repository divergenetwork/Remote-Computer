//! Who may use a computer: its rules.
//!
//! The rules:
//!
//! 1. **A computer has two lists of rules**, one that permits and one that
//!    forbids. Each rule names who it is for: every agent, every account
//!    agent, the agents with a tag, the account agents with a tag, one
//!    agent, one account agent, or every agent one account holds. "Every"
//!    is for the permit list alone. An agent is one of this civilization's that
//!    has Remote-Computer; an account agent is one an account holds here
//!    with Remote-Computer attached.
//! 2. **The forbid list is applied first**: a user any of its rules names
//!    may not use the computer, whatever the permit list says.
//! 3. **Otherwise a user may use the computer** when any rule of its allow
//!    list names them. With no rule naming them, they may not.
//! 4. **A tag is the agent's own**, or the account agent's own, as the
//!    civilization has it when the rules are applied: an account's own tags are
//!    not its agents'.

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
    /// Every account agent.
    AllAccountAgents,
    /// The agents with this tag.
    AgentsTagged(String),
    /// The account agents with this tag.
    AccountAgentsTagged(String),
    /// One agent, by its template and its index.
    Agent { template: String, index: i64 },
    /// One account agent: the account, by its identity, and the agent, by
    /// the identity of the civilization it is of, and its template and index
    /// there.
    AccountAgent { issuer: String, subject: String, civilization_issuer: String, civilization_subject: String, template: String, index: i64 },
    /// Every agent one account holds, by the account's identity.
    AccountAgentsOf { issuer: String, subject: String },
}

impl Who {
    /// The one user it names, where it names one.
    pub fn user(&self) -> Option<User> {
        match self {
            Who::Agent { template, index } => Some(User::Agent { template: template.clone(), index: *index }),
            Who::AccountAgent { issuer, subject, civilization_issuer, civilization_subject, template, index } => Some(User::AccountAgent {
                issuer: issuer.clone(),
                subject: subject.clone(),
                civilization_issuer: civilization_issuer.clone(),
                civilization_subject: civilization_subject.clone(),
                template: template.clone(),
                index: *index,
            }),
            _ => None,
        }
    }

    /// Whether it is for everyone of a kind: for the permit list alone.
    pub fn everyone(&self) -> bool {
        matches!(self, Who::AllAgents | Who::AllAccountAgents)
    }

    /// Whether it names `user`, whose tags are `tags`.
    pub fn names(&self, user: &User, tags: &[String]) -> bool {
        match (self, user) {
            (Who::AllAgents, User::Agent { .. }) | (Who::AllAccountAgents, User::AccountAgent { .. }) => true,
            (Who::AgentsTagged(tag), User::Agent { .. }) | (Who::AccountAgentsTagged(tag), User::AccountAgent { .. }) => tags.contains(tag),
            (Who::Agent { .. } | Who::AccountAgent { .. }, _) => self.user().as_ref() == Some(user),
            (Who::AccountAgentsOf { issuer, subject }, User::AccountAgent { issuer: theirs, subject: their_subject, .. }) => issuer == theirs && subject == their_subject,
            _ => false,
        }
    }

    /// Whether its naming `user` turns on `user`'s tags.
    fn by_tag(&self, user: &User) -> bool {
        matches!((self, user), (Who::AgentsTagged(_), User::Agent { .. }) | (Who::AccountAgentsTagged(_), User::AccountAgent { .. }))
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

    fn held(subject: &str, index: i64) -> User {
        User::AccountAgent { issuer: "i".into(), subject: subject.into(), civilization_issuer: "i".into(), civilization_subject: "d".into(), template: "t".into(), index }
    }

    #[test]
    fn a_rule_reads_as_it_is_written() {
        for (who, written) in [
            (Who::AllAgents, json!("all_agents")),
            (Who::AllAccountAgents, json!("all_account_agents")),
            (Who::AgentsTagged("team".into()), json!({"agents_tagged": "team"})),
            (Who::AccountAgentsTagged("ops".into()), json!({"account_agents_tagged": "ops"})),
            (Who::Agent { template: "t".into(), index: 2 }, json!({"agent": {"template": "t", "index": 2}})),
            (
                Who::AccountAgent { issuer: "i".into(), subject: "s".into(), civilization_issuer: "di".into(), civilization_subject: "ds".into(), template: "t".into(), index: 2 },
                json!({"account_agent": {"issuer": "i", "subject": "s", "civilization_issuer": "di", "civilization_subject": "ds", "template": "t", "index": 2}}),
            ),
            (Who::AccountAgentsOf { issuer: "i".into(), subject: "s".into() }, json!({"account_agents_of": {"issuer": "i", "subject": "s"}})),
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
        assert!(!may(&rules, &held("s", 0), &[]), "all agents is no account agent");
    }

    #[test]
    fn an_accounts_agents_one_by_one_or_all_together() {
        let rules = vec![(List::Permit, Who::AccountAgentsOf { issuer: "i".into(), subject: "s".into() }), (List::Forbid, Who::AccountAgent { issuer: "i".into(), subject: "s".into(), civilization_issuer: "i".into(), civilization_subject: "d".into(), template: "t".into(), index: 1 })];
        assert!(may(&rules, &held("s", 0), &[]));
        assert!(!may(&rules, &held("s", 1), &[]), "the forbid list wins");
        assert!(!may(&rules, &held("other", 0), &[]), "another account's agent");
        assert!(!may(&rules, &agent(0), &[]));
        assert!(may(&vec![(List::Permit, Who::AllAccountAgents)], &held("other", 0), &[]));
    }

    #[test]
    fn tags_are_the_users_own_kind() {
        let rules = vec![(List::Permit, Who::AgentsTagged("team".into())), (List::Forbid, Who::AccountAgentsTagged("team".into()))];
        let team = ["team".to_string()];
        assert!(may(&rules, &agent(0), &team));
        assert!(!may(&rules, &agent(0), &[]));
        assert!(!may(&rules, &held("s", 0), &team));
        assert!(needs_tags(&rules, &agent(0)) && needs_tags(&rules, &held("s", 0)));
        assert!(!needs_tags(&vec![(List::Permit, Who::AllAgents)], &agent(0)));
    }

    #[test]
    fn no_rule_is_no_one() {
        assert!(!may(&Vec::new(), &agent(0), &[]));
    }
}
