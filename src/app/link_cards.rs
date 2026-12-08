//! Cards under messages that link to something on Discord: invites. What to
//! show is found in the text; the details are fetched once per link and kept
//! in a bounded cache.

use std::collections::HashMap;

use iced::Task;

use super::{App, Done, Message};
use crate::net::extras::{InvitePreview, parse_invite_code};

/// Cards drawn under one message.
const MAX_PER_MESSAGE: usize = 3;
/// Looked-up links kept; one more starts over.
const MAX_CACHED: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Link {
    Invite(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup<T> {
    Loading,
    Ready(T),
    /// Expired, unknown or not ours to see.
    Gone,
}

#[derive(Debug, Default)]
pub struct Cards {
    pub invites: HashMap<String, Lookup<InvitePreview>>,
}

/// The Discord links of a message, in order and without repeats. Links in
/// code or wrapped in `<>` (preview suppressed) are left alone.
pub fn links(content: &str) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    // Odd pieces between backticks are code.
    for (i, piece) in content.replace("```", "`").split('`').enumerate() {
        if i % 2 == 1 {
            continue;
        }
        for word in piece.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '|' | '*')) {
            if word.starts_with('<') {
                continue;
            }
            let word = word.trim_end_matches(['.', ',', '!', '?', ':', ';', '"', '\'']);
            if let Some(l) = link(word)
                && !out.contains(&l)
            {
                out.push(l);
                if out.len() == MAX_PER_MESSAGE {
                    return out;
                }
            }
        }
    }
    out
}

/// The address of `word` after the scheme and `www.`, when it is a web link
/// or a bare Discord one.
fn bare(word: &str) -> &str {
    let t = word
        .strip_prefix("https://")
        .or_else(|| word.strip_prefix("http://"))
        .unwrap_or(word);
    t.strip_prefix("www.").unwrap_or(t)
}

fn link(word: &str) -> Option<Link> {
    let rest = bare(word);
    let is_invite = [
        "discord.gg/",
        "discord.com/invite/",
        "discordapp.com/invite/",
    ]
    .iter()
    .any(|p| rest.starts_with(p));
    if is_invite {
        return parse_invite_code(word).map(Link::Invite);
    }
    None
}

impl App {
    /// Looks up what the loaded messages of the open channel link to.
    pub(super) fn request_link_cards(&mut self) -> Task<Message> {
        if !self.show_embeds() {
            return Task::none();
        }
        let Some(w) = self.open_channel().and_then(|c| self.chat.messages.get(&c)) else {
            return Task::none();
        };
        let wanted: Vec<Link> = w
            .messages
            .iter()
            .rev()
            .take(60)
            .flat_map(|m| links(&m.content))
            .collect();
        let mut tasks = Vec::new();
        for l in wanted {
            match l {
                Link::Invite(code) => {
                    if self.cards.invites.contains_key(&code) || tasks.len() >= 5 {
                        continue;
                    }
                    if self.cards.invites.len() >= MAX_CACHED {
                        self.cards.invites.clear();
                    }
                    if self.cfg.mock {
                        let found =
                            crate::mock::invite_preview(&code).map_or(Lookup::Gone, Lookup::Ready);
                        self.cards.invites.insert(code, found);
                        continue;
                    }
                    self.cards.invites.insert(code.clone(), Lookup::Loading);
                    let rest = self.rest.clone();
                    tasks.push(Task::perform(
                        async move {
                            let found = rest.invite(&code).await.ok();
                            (code, found)
                        },
                        |(code, found)| Message::Done(Done::InviteCard(code, found.map(Box::new))),
                    ));
                }
            }
        }
        Task::batch(tasks)
    }

    pub(super) fn on_invite_card(
        &mut self,
        code: String,
        found: Option<Box<InvitePreview>>,
    ) -> Task<Message> {
        let found = found.map_or(Lookup::Gone, |p| Lookup::Ready(*p));
        self.cards.invites.insert(code, found);
        self.request_images()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(c: &str) -> Link {
        Link::Invite(c.into())
    }

    #[test]
    fn invite_links_are_found_in_text() {
        assert_eq!(
            links("join https://discord.gg/abc-1, or discord.com/invite/Zz!"),
            [invite("abc-1"), invite("Zz")]
        );
        assert_eq!(
            links("(www.discord.gg/abc) discord.gg/abc"),
            [invite("abc")]
        );
    }

    #[test]
    fn plain_words_code_and_suppressed_links_are_not_invites() {
        for text in [
            "abc",
            "see example.com/invite/abc",
            "`discord.gg/abc`",
            "```\ndiscord.gg/abc\n```",
            "<https://discord.gg/abc>",
            "discord.gg/",
        ] {
            assert_eq!(links(text), [], "{text}");
        }
    }

    #[test]
    fn a_message_gets_a_few_cards_at_most() {
        let text = "discord.gg/a discord.gg/b discord.gg/c discord.gg/d";
        assert_eq!(links(text).len(), MAX_PER_MESSAGE);
    }
}
