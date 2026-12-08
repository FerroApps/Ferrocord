//! Service messages ("X joined", "X pinned a message"…): which message
//! types are one, and the line the chat shows for each. Pure data; the view
//! is `ui::system_message`.

use crate::i18n::{tr, trf};
use crate::net::model::Message;

/// What kind of picture goes in front of the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Join,
    Leave,
    Edit,
    Pin,
    Boost,
    Thread,
    Announce,
    Warning,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Line {
    pub glyph: Glyph,
    pub text: String,
}

/// Names the caller resolved (nickname-aware).
pub struct Names<'a> {
    pub author: &'a str,
    /// The user the message is about (added / removed from a group).
    pub target: Option<&'a str>,
}

/// The line of a service message, or `None` for an ordinary one (and for
/// the call message, which has its own row).
pub fn describe(m: &Message, names: &Names<'_>) -> Option<Line> {
    use Glyph as G;
    let name = names.author;
    let content = m.content.as_str();
    let someone = tr("Someone");
    let target = names.target.unwrap_or(someone);
    let one = |glyph, template: &str| {
        Some(Line {
            glyph,
            text: trf(template, &[("name", &name)]),
        })
    };
    let with = |glyph, template: &str, value: &str| {
        Some(Line {
            glyph,
            text: trf(template, &[("name", &name), ("value", &value)]),
        })
    };
    match m.kind {
        1 => with(G::Join, tr("{name} added {value} to the group."), target),
        2 if m.mentioned().first().is_none_or(|u| u.id == m.author.id) => {
            one(G::Leave, tr("{name} left the group."))
        }
        2 => with(
            G::Leave,
            tr("{name} removed {value} from the group."),
            target,
        ),
        4 => with(
            G::Edit,
            tr("{name} changed the channel name: {value}"),
            content,
        ),
        5 => one(G::Edit, tr("{name} changed the channel icon.")),
        6 => one(G::Pin, tr("{name} pinned a message to this channel.")),
        7 => one(G::Join, welcome(m.timestamp_ms())),
        8 if content.parse::<u32>().is_ok_and(|n| n > 1) => with(
            G::Boost,
            tr("{name} just boosted the server {value} times!"),
            content,
        ),
        8 => one(G::Boost, tr("{name} just boosted the server!")),
        9..=11 => {
            let level = (m.kind - 8).to_string();
            Some(Line {
                glyph: G::Boost,
                text: trf(
                    tr("{name} just boosted the server! It has reached level {level}."),
                    &[("name", &name), ("level", &level)],
                ),
            })
        }
        12 => with(
            G::Announce,
            tr("{name} added {value} to this channel."),
            content,
        ),
        14 => one(
            G::Warning,
            tr("This server has been removed from Server Discovery."),
        ),
        15 => one(
            G::Announce,
            tr("This server is eligible for Server Discovery again."),
        ),
        16 => one(
            G::Warning,
            tr("This server has failed Server Discovery activity requirements for a week."),
        ),
        17 => one(
            G::Warning,
            tr("This server has failed Server Discovery activity requirements for several weeks."),
        ),
        18 => with(G::Thread, tr("{name} started a thread: {value}"), content),
        21 => one(G::Thread, tr("{name} started a thread from a message.")),
        22 => one(G::Join, tr("Invite your friends to this server.")),
        24 => one(G::Warning, tr("AutoMod flagged a message.")),
        25 => one(G::Boost, tr("{name} subscribed to this server!")),
        26 => one(G::Boost, tr("This feature needs a premium subscription.")),
        27 => with(G::Announce, tr("{name} started a stage: {value}"), content),
        28 => with(G::Announce, tr("{name} ended the stage: {value}"), content),
        29 => one(G::Announce, tr("{name} is now a speaker.")),
        31 => with(
            G::Edit,
            tr("{name} changed the stage topic: {value}"),
            content,
        ),
        32 => one(
            G::Boost,
            tr("{name} upgraded an app to premium for this server!"),
        ),
        36 => one(G::Warning, tr("{name} enabled security actions.")),
        37 => one(G::Warning, tr("{name} disabled security actions.")),
        38 => one(G::Warning, tr("{name} reported a raid.")),
        39 => one(G::Warning, tr("{name} reported a false alarm.")),
        44 => one(G::Boost, tr("{name} made a purchase.")),
        46 => one(G::Announce, tr("{name}'s poll has closed.")),
        _ => None,
    }
}

/// Whether messages of this type are service messages.
pub fn is_system(kind: u8) -> bool {
    matches!(
        kind,
        1 | 2 | 4..=12 | 14..=18 | 21 | 22 | 24..=29 | 31 | 32 | 36..=39 | 44 | 46
    )
}

/// The welcome line of a join message: the same message always gets the
/// same one, picked by its timestamp like the official client.
fn welcome(timestamp_ms: u64) -> &'static str {
    let all = [
        tr("{name} joined the party."),
        tr("{name} is here."),
        tr("Welcome, {name}. We hope you brought pizza."),
        tr("A wild {name} appeared."),
        tr("{name} just landed."),
        tr("{name} just slid into the server."),
        tr("{name} just showed up!"),
        tr("Welcome {name}. Say hi!"),
        tr("{name} hopped into the server."),
        tr("Everyone welcome {name}!"),
        tr("Glad you're here, {name}."),
        tr("Good to see you, {name}."),
        tr("Yay you made it, {name}!"),
    ];
    all[(timestamp_ms % all.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::model::{Snowflake, User};

    fn msg(kind: u8, content: &str) -> Message {
        let author = User {
            id: Snowflake(3),
            username: "ana".into(),
            ..Default::default()
        };
        let mut m = crate::mock::text_message(Snowflake(1), Snowflake(2), author, content);
        m.kind = kind;
        m
    }

    fn text(m: &Message, target: Option<&str>) -> Option<String> {
        describe(
            m,
            &Names {
                author: "Ana",
                target,
            },
        )
        .map(|l| l.text)
    }

    #[test]
    fn ordinary_replies_commands_and_calls_have_no_service_line() {
        for kind in [0, 3, 19, 20, 23] {
            assert_eq!(text(&msg(kind, "hi"), None), None, "{kind}");
            assert!(!is_system(kind), "{kind}");
        }
    }

    #[test]
    fn every_service_type_has_a_line() {
        for kind in 0..=60u8 {
            assert_eq!(
                text(&msg(kind, "x"), None).is_some(),
                is_system(kind),
                "{kind}"
            );
        }
    }

    #[test]
    fn the_line_names_who_and_what() {
        assert_eq!(
            text(&msg(6, ""), None).as_deref(),
            Some("Ana pinned a message to this channel.")
        );
        assert_eq!(
            text(&msg(4, "new name"), None).as_deref(),
            Some("Ana changed the channel name: new name")
        );
        assert_eq!(
            text(&msg(1, ""), Some("Bo")).as_deref(),
            Some("Ana added Bo to the group.")
        );
        assert_eq!(
            text(&msg(8, "3"), None).as_deref(),
            Some("Ana just boosted the server 3 times!")
        );
        assert_eq!(
            text(&msg(10, ""), None).as_deref(),
            Some("Ana just boosted the server! It has reached level 2.")
        );
    }

    #[test]
    fn leaving_and_being_removed_read_differently() {
        let mut m = msg(2, "");
        m.set_mentioned(vec![m.author.clone()]);
        assert_eq!(
            text(&m, Some("Ana")).as_deref(),
            Some("Ana left the group.")
        );
        m.set_mentioned(vec![User {
            id: Snowflake(9),
            ..Default::default()
        }]);
        assert_eq!(
            text(&m, Some("Bo")).as_deref(),
            Some("Ana removed Bo from the group.")
        );
    }

    #[test]
    fn the_welcome_line_is_stable_per_message() {
        let m = msg(7, "");
        assert_eq!(text(&m, None), text(&m, None));
        assert!(text(&m, None).is_some_and(|t| t.contains("Ana")));
    }
}
