//! The "NEW" divider and the "N new messages" bar: where unread began in
//! the open channel. Opening a channel acknowledges it at once, so the
//! last-read id from before that is kept here until the user moves on.

use crate::net::model::{ChannelId, Message, MessageId, UserId};

/// Unread starts after `last_read` in `channel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub channel: ChannelId,
    pub last_read: MessageId,
}

/// The unread part of a loaded window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread {
    pub first: MessageId,
    pub count: usize,
    /// The window starts inside the unread part: there are more.
    pub more: bool,
}

/// Messages of others newer than the marker (oldest first in `messages`).
/// `reached_start`: the window holds the channel's first message.
pub fn unread<'a>(
    marker: Marker,
    messages: impl IntoIterator<Item = &'a Message>,
    me: Option<UserId>,
    reached_start: bool,
) -> Option<Unread> {
    let mut older = false;
    let mut first = None;
    let mut count = 0;
    for m in messages {
        if m.channel_id != marker.channel {
            continue;
        }
        if m.id <= marker.last_read {
            older = true;
        } else if Some(m.author.id) != me && !m.pending && !m.failed {
            first.get_or_insert(m.id);
            count += 1;
        }
    }
    Some(Unread {
        first: first?,
        count,
        more: !older && !reached_start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::model::{Snowflake, User};

    fn msg(id: u64, author: u64) -> Message {
        let user = User {
            id: Snowflake(author),
            ..Default::default()
        };
        crate::mock::text_message(Snowflake(1), Snowflake(id), user, "x")
    }

    const MARKER: Marker = Marker {
        channel: Snowflake(1),
        last_read: Snowflake(10),
    };

    #[test]
    fn counts_other_peoples_messages_after_the_marker() {
        let list = [msg(9, 2), msg(10, 2), msg(11, 7), msg(12, 2), msg(13, 2)];
        let u = unread(MARKER, &list, Some(Snowflake(7)), false).unwrap();
        assert_eq!((u.first, u.count, u.more), (Snowflake(12), 2, false));
    }

    #[test]
    fn a_window_that_starts_inside_the_unread_part_says_there_are_more() {
        let list = [msg(11, 2), msg(12, 2)];
        assert!(unread(MARKER, &list, None, false).unwrap().more);
        assert!(!unread(MARKER, &list, None, true).unwrap().more);
    }

    #[test]
    fn nothing_new_means_no_divider() {
        assert_eq!(unread(MARKER, &[msg(10, 2)], None, false), None);
    }
}
