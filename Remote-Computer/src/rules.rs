//! Who may use a computer: its rules.
//!
//! The rules:
//!
//! 1. **A computer has two lists of rules**, one that allows and one that
//!    disallows. Each rule names who it is for: every agent, every account,
//!    the agents with a tag, the accounts with a tag, one agent, or one
//!    account. "Every" is for the allow list alone.
//! 2. **The disallow list is applied first**: a user any of its rules names
//!    may not use the computer, whatever the allow list says.
//! 3. **Otherwise a user may use the computer** when any rule of its allow
//!    list names them. With no rule naming them, they may not.
//! 4. **A tag is the agent's or the account's own**, as the daemon has it
//!    when the rules are applied.

use serde::{Deserialize, Serialize};

use crate::caller::User;

/// Which list a rule is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Allow,
    Disallow,
}

impl List {
    /// The list, as the store has it.
    pub fn as_str(self) -> &'static str {
        match self {
            List::Allow => "allow",
            List::Disallow => "disallow",
        }
    }

    /// The list the store names.
    pub fn from_str(name: &str) -> Option<List> {
        match name {
            "allow" => Some(List::Allow),
            "disallow" => Some(List::Disallow),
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
    /// Every account.
    AllAccounts,
    /// The agents with this tag.
    AgentsTagged(String),
    /// The accounts with this tag.
    AccountsTagged(String),
    /// One agent, by its template and its index.
    Agent { template: String, index: i64 },
    /// One account, by its identity.
    Account { issuer: String, subject: String },
}

impl Who {
    /// The one user it names, where it names one.
    pub fn user(&self) -> Option<User> {
        match self {
            Who::Agent { template, index } => Some(User::Agent { template: template.clone(), index: *index }),
            Who::Account { issuer, subject } => Some(User::Account { issuer: issuer.clone(), subject: subject.clone() }),
            _ => None,
        }
    }

    /// Whether it names `user`, whose tags are `tags`.
    pub fn names(&self, user: &User, tags: &[String]) -> bool {
        match (self, user) {
            (Who::AllAgents, User::Agent { .. }) | (Who::AllAccounts, User::Account { .. }) => true,
            (Who::AgentsTagged(tag), User::Agent { .. }) | (Who::AccountsTagged(tag), User::Account { .. }) => tags.contains(tag),
            (Who::Agent { template, index }, User::Agent { template: theirs, index: their_index }) => template == theirs && index == their_index,
            (Who::Account { issuer, subject }, User::Account { issuer: theirs, subject: their_subject }) => issuer == theirs && subject == their_subject,
            _ => false,
        }
    }

    /// Whether its naming `user` turns on `user`'s tags.
    fn by_tag(&self, user: &User) -> bool {
        matches!((self, user), (Who::AgentsTagged(_), User::Agent { .. }) | (Who::AccountsTagged(_), User::Account { .. }))
    }

    /// Its name in the store: the same rule is always the same name.
    pub fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// A computer's rules.
pub type Rules = Vec<(List, Who)>;

/// Whether applying `rules` to `user` needs `user`'s tags (rule 4): asked
/// first, so the daemon is asked for them only when they matter.
pub fn needs_tags(rules: &Rules, user: &User) -> bool {
    rules.iter().any(|(_, who)| who.by_tag(user))
}

/// Whether `user`, whose tags are `tags`, may use a computer of `rules`:
/// rules 2 and 3.
pub fn may(rules: &Rules, user: &User, tags: &[String]) -> bool {
    let named = |list: List| rules.iter().any(|(of, who)| *of == list && who.names(user, tags));
    !named(List::Disallow) && named(List::Allow)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn agent(index: i64) -> User {
        User::Agent { template: "t".into(), index }
    }

    fn account(subject: &str) -> User {
        User::Account { issuer: "i".into(), subject: subject.into() }
    }

    #[test]
    fn a_rule_reads_as_it_is_written() {
        for (who, written) in [
            (Who::AllAgents, json!("all_agents")),
            (Who::AllAccounts, json!("all_accounts")),
            (Who::AgentsTagged("team".into()), json!({"agents_tagged": "team"})),
            (Who::AccountsTagged("ops".into()), json!({"accounts_tagged": "ops"})),
            (Who::Agent { template: "t".into(), index: 2 }, json!({"agent": {"template": "t", "index": 2}})),
            (Who::Account { issuer: "i".into(), subject: "s".into() }, json!({"account": {"issuer": "i", "subject": "s"}})),
        ] {
            assert_eq!(serde_json::to_value(&who).expect("written"), written);
            assert_eq!(serde_json::from_value::<Who>(written).expect("read"), who);
        }
    }

    #[test]
    fn all_agents_but_one() {
        let rules = vec![(List::Allow, Who::AllAgents), (List::Disallow, Who::Agent { template: "t".into(), index: 1 })];
        assert!(may(&rules, &agent(0), &[]));
        assert!(!may(&rules, &agent(1), &[]));
        assert!(!may(&rules, &account("s"), &[]), "all agents is no account");
    }

    #[test]
    fn the_disallow_list_wins() {
        let rules = vec![(List::Allow, Who::Account { issuer: "i".into(), subject: "s".into() }), (List::Disallow, Who::AllAccounts)];
        assert!(!may(&rules, &account("s"), &[]));
    }

    #[test]
    fn tags_are_the_users_own_kind() {
        let rules = vec![(List::Allow, Who::AgentsTagged("team".into())), (List::Disallow, Who::AccountsTagged("team".into()))];
        let team = ["team".to_string()];
        assert!(may(&rules, &agent(0), &team));
        assert!(!may(&rules, &agent(0), &[]));
        assert!(!may(&rules, &account("s"), &team));
        assert!(needs_tags(&rules, &agent(0)) && needs_tags(&rules, &account("s")));
        assert!(!needs_tags(&vec![(List::Allow, Who::AllAgents)], &agent(0)));
    }

    #[test]
    fn no_rule_is_no_one() {
        assert!(!may(&Vec::new(), &agent(0), &[]));
    }
}
