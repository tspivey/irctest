//! Activity in tabs the user isn't looking at, for Alt+A to jump to.
//!
//! Each tab keeps the highest [`Level`] seen since it was last selected. Alt+A goes to the tab
//! with the highest level, the most recent first among equals; selecting a tab clears it.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// A channel message.
    Public,
    /// A channel message that mentions us.
    Highlight,
    /// A message in a private conversation.
    Private,
}

impl Level {
    pub fn of(private: bool, mentions_me: bool) -> Self {
        if private {
            Level::Private
        } else if mentions_me {
            Level::Highlight
        } else {
            Level::Public
        }
    }

    /// What's spoken after the tab name when Alt+A lands on it.
    pub fn name(self) -> &'static str {
        match self {
            Level::Public => "public message",
            Level::Highlight => "highlight",
            Level::Private => "private message",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub level: Level,
    /// When the latest message arrived, as a counter that only goes up.
    pub seq: u64,
}

impl Activity {
    /// A tab's activity after another message at `level`: the level never drops until the tab
    /// is selected, but the message still counts as the tab's latest.
    pub fn raise(current: Option<Activity>, level: Level, seq: u64) -> Activity {
        Activity {
            level: current.map_or(level, |c| c.level.max(level)),
            seq,
        }
    }
}

/// The item whose activity Alt+A should go to next.
pub fn next<K>(items: impl IntoIterator<Item = (K, Activity)>) -> Option<(K, Activity)> {
    items
        .into_iter()
        .max_by_key(|(_, activity)| (activity.level, activity.seq))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(level: Level, seq: u64) -> Activity {
        Activity { level, seq }
    }

    #[test]
    fn levels() {
        assert_eq!(Level::of(true, true), Level::Private, "private beats highlight");
        assert_eq!(Level::of(false, true), Level::Highlight);
        assert_eq!(Level::of(false, false), Level::Public);
    }

    #[test]
    fn level_stays_raised_but_latest_message_counts() {
        let highlight = Activity::raise(None, Level::Highlight, 1);
        assert_eq!(Activity::raise(Some(highlight), Level::Public, 5), at(Level::Highlight, 5));
        assert_eq!(Activity::raise(Some(highlight), Level::Private, 6), at(Level::Private, 6));
    }

    #[test]
    fn highest_level_then_most_recent() {
        let tabs = [
            ("#busy", at(Level::Public, 9)),
            ("#mention", at(Level::Highlight, 2)),
            ("bob", at(Level::Private, 1)),
            ("alice", at(Level::Private, 3)),
        ];
        assert_eq!(next(tabs).map(|(k, _)| k), Some("alice"));
        assert_eq!(next(tabs[..2].iter().copied()).map(|(k, _)| k), Some("#mention"));
        assert_eq!(next(Vec::<(&str, Activity)>::new()), None);
    }
}
