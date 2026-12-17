//! A page of a list: `count` items, `after` one and `before` another.
//!
//! The rules:
//!
//! 1. **A list is in its order** (computers by name, users as `list_users`
//!    names them), and a page is items strictly between `after` and
//!    `before`, either absent.
//! 2. **Forward by default**: the first `count` items after `after`. With
//!    `before` and no `after`, the last `count` items before `before`, so
//!    a list is read backward a page at a time.
//! 3. **`count` is 1 to [`MOST`]**; [`DEFAULT`] where absent.
//! 4. **A page says whether there is more** before it and after it.

use serde::Serialize;

use crate::failure::Failure;

/// The most a page holds: rule 3.
pub const MOST: usize = 1000;

/// What a page holds where `count` is absent: rule 3.
pub const DEFAULT: usize = 100;

/// A page, and whether there is more on each side of it: rule 4.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub more_before: bool,
    pub more_after: bool,
}

/// `count`, checked: rule 3.
pub fn count(count: Option<usize>) -> Result<usize, Failure> {
    match count {
        None => Ok(DEFAULT),
        Some(count) if (1..=MOST).contains(&count) => Ok(count),
        Some(count) => Err(Failure::Parameters(format!("`count` is from 1 to {MOST}, and {count} is not"))),
    }
}

/// The page of `items`, which are in the order of `key`: rules 1, 2 and 4.
pub fn page<T, K: Ord>(items: Vec<T>, key: impl Fn(&T) -> K, after: Option<&K>, before: Option<&K>, count: usize) -> Page<T> {
    let total = items.len();
    let start = after.map_or(0, |after| items.partition_point(|item| key(item) <= *after));
    let end = before.map_or(total, |before| items.partition_point(|item| key(item) < *before)).max(start);
    let (from, to) = if before.is_some() && after.is_none() { (end.saturating_sub(count).max(start), end) } else { (start, (start + count).min(end)) };
    let items: Vec<T> = items.into_iter().skip(from).take(to - from).collect();
    Page { items, more_before: from > 0, more_after: to < total }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<&'static str> {
        vec!["a", "b", "c", "d", "e"]
    }

    fn of(after: Option<&str>, before: Option<&str>, count: usize) -> Page<&'static str> {
        page(names(), |name| name.to_string(), after.map(str::to_string).as_ref(), before.map(str::to_string).as_ref(), count)
    }

    #[test]
    fn forward_from_the_start_and_after_an_item() {
        assert_eq!(of(None, None, 2), Page { items: vec!["a", "b"], more_before: false, more_after: true });
        assert_eq!(of(Some("b"), None, 2), Page { items: vec!["c", "d"], more_before: true, more_after: true });
        assert_eq!(of(Some("d"), None, 2), Page { items: vec!["e"], more_before: true, more_after: false });
    }

    #[test]
    fn backward_before_an_item() {
        assert_eq!(of(None, Some("d"), 2), Page { items: vec!["b", "c"], more_before: true, more_after: true });
        assert_eq!(of(None, Some("b"), 2), Page { items: vec!["a"], more_before: false, more_after: true });
    }

    #[test]
    fn between_two_items() {
        assert_eq!(of(Some("a"), Some("e"), 10), Page { items: vec!["b", "c", "d"], more_before: true, more_after: true });
        assert_eq!(of(Some("d"), Some("b"), 10).items, Vec::<&str>::new());
    }

    #[test]
    fn an_item_no_longer_listed_still_marks_a_place() {
        assert_eq!(of(Some("bb"), None, 1).items, vec!["c"]);
    }

    #[test]
    fn count_is_one_to_a_thousand() {
        assert_eq!(count(None).expect("the default"), 100);
        assert!(count(Some(0)).is_err() && count(Some(1001)).is_err() && count(Some(1000)).is_ok());
    }
}
