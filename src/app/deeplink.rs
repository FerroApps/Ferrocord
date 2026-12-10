//! Links into Discord that open inside the app: `discord://` ones from the
//! system and `https://discord.com/channels/...` ones clicked in messages.
//! Following one only navigates; nothing is joined or sent.

use iced::Task;

use super::App;
use super::message::{Message, Ui};
use crate::auth::AuthState;
use crate::i18n::tr;
use crate::net::model::{ChannelId, GuildId, MessageId, Snowflake};

/// Longest link taken from outside the app.
const MAX_LEN: usize = 256;

/// Where a link points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// `channels/@me`: the direct messages page.
    Home,
    Guild(GuildId),
    Channel {
        channel: ChannelId,
        message: Option<MessageId>,
    },
}

/// Whether `s` looks like a `discord://` link safe to carry around: short,
/// printable and free of spaces and quotes.
pub fn is_app_link(s: &str) -> bool {
    s.starts_with("discord://")
        && s.len() <= MAX_LEN
        && s.chars().all(|c| c.is_ascii_graphic() && c != '"')
}

/// What a `discord://` or `https://discord.com/channels/...` link points at.
pub fn parse(url: &str) -> Option<Target> {
    let path = if let Some(rest) = url.strip_prefix("discord://") {
        // The host is `-`, empty or Discord's own.
        let (host, path) = rest.split_once('/')?;
        matches!(host, "" | "-" | "discord.com" | "discordapp.com").then_some(path)?
    } else {
        let rest = url.strip_prefix("https://")?;
        let (host, path) = rest.split_once('/')?;
        let host = ["www.", "ptb.", "canary."]
            .iter()
            .find_map(|p| host.strip_prefix(p))
            .unwrap_or(host);
        matches!(host, "discord.com" | "discordapp.com").then_some(path)?
    };
    let path = path.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let id = |s: &str| s.parse::<u64>().ok().filter(|n| *n > 0).map(Snowflake);
    let scope = |s: &str| s == "@me" || id(s).is_some();
    match parts.as_slice() {
        ["channels", "@me"] => Some(Target::Home),
        ["channels", g] => id(g).map(Target::Guild),
        ["channels", g, c] if scope(g) => Some(Target::Channel {
            channel: id(c)?,
            message: None,
        }),
        ["channels", g, c, m] if scope(g) => Some(Target::Channel {
            channel: id(c)?,
            message: Some(id(m)?),
        }),
        _ => None,
    }
}

impl App {
    /// Shows `target` in the app; `None` when it is not something this
    /// account's loaded servers and conversations can show.
    pub(super) fn follow_target(&mut self, target: Target) -> Option<Task<Message>> {
        if !matches!(self.auth, AuthState::LoggedIn { .. }) {
            return None;
        }
        let known = match target {
            Target::Home => true,
            Target::Guild(g) => self.chat.guild(g).is_some(),
            Target::Channel { channel, .. } => self
                .chat
                .channels
                .get(&channel)
                .is_some_and(|c| c.kind.is_textual()),
        };
        if !known {
            return None;
        }
        let close = if self.settings_open {
            self.update_ui(Ui::CloseSettings)
        } else {
            Task::none()
        };
        self.lightbox = None;
        let open = match target {
            Target::Home => self.update_ui(Ui::SelectHome),
            Target::Guild(g) => self.update_ui(Ui::SelectGuild(g)),
            Target::Channel {
                channel,
                message: Some(m),
            } => self.jump_to(channel, m),
            Target::Channel { channel, .. } => self.update_ui(Ui::SelectChannel(channel)),
        };
        Some(Task::batch([close, open]))
    }

    /// A `discord://` link from the system: shows the window and follows it,
    /// now or once connected.
    pub(super) fn open_deep_link(&mut self, link: &str) -> Task<Message> {
        self.pending_deep_link = parse(link);
        let show = self.show_window();
        Task::batch([show, self.follow_pending_link(false)])
    }

    /// Follows the waiting link if possible. `give_up`: everything is loaded,
    /// so a link that still cannot be shown never will.
    pub(super) fn follow_pending_link(&mut self, give_up: bool) -> Task<Message> {
        let Some(target) = self.pending_deep_link else {
            return Task::none();
        };
        match self.follow_target(target) {
            Some(task) => {
                self.pending_deep_link = None;
                task
            }
            None => {
                if give_up {
                    self.pending_deep_link = None;
                    self.toast = Some(tr("That link cannot be opened with this account.").into());
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock;

    fn channel(c: u64, m: Option<u64>) -> Option<Target> {
        Some(Target::Channel {
            channel: Snowflake(c),
            message: m.map(Snowflake),
        })
    }

    #[test]
    fn parses_both_schemes() {
        assert_eq!(parse("discord://-/channels/1/2"), channel(2, None));
        assert_eq!(parse("discord:///channels/1/2/3"), channel(2, Some(3)));
        assert_eq!(
            parse("discord://discord.com/channels/@me/5"),
            channel(5, None)
        );
        assert_eq!(
            parse("https://ptb.discord.com/channels/1/2?x=1"),
            channel(2, None)
        );
        assert_eq!(
            parse("https://discord.com/channels/@me"),
            Some(Target::Home)
        );
        assert_eq!(
            parse("discord://-/channels/9"),
            Some(Target::Guild(Snowflake(9)))
        );
        for no in [
            "discord://-/invite/abc",
            "discord://evil.example/channels/1/2",
            "https://discord.com.evil.example/channels/1/2",
            "https://evil.example/channels/1/2",
            "http://discord.com/channels/1/2",
            "https://discord.com/channels/x/2",
            "https://discord.com/channels/1/0",
        ] {
            assert_eq!(parse(no), None, "{no}");
        }
    }

    #[test]
    fn only_clean_discord_links_come_from_outside() {
        assert!(is_app_link("discord://-/channels/1/2"));
        assert!(!is_app_link("https://discord.com/channels/1/2"));
        assert!(!is_app_link("discord://a\" --screenshot"));
        assert!(!is_app_link(&format!("discord://{}", "a".repeat(300))));
    }

    #[test]
    fn a_known_channel_opens_and_an_unknown_one_does_not() {
        let (mut a, _) = App::boot(crate::config::Config::for_tests());
        let url = format!("discord://-/channels/@me/{}", mock::DM_ALICE);
        let _ = a.open_deep_link(&url);
        assert_eq!(a.open_channel(), Some(mock::DM_ALICE));
        assert_eq!(a.pending_deep_link, None);
        let _ = a.open_deep_link("discord://-/channels/1/999999");
        assert!(a.pending_deep_link.is_some(), "waits for READY");
        let _ = a.follow_pending_link(true);
        assert_eq!(a.pending_deep_link, None);
        assert!(a.toast.is_some());
    }
}
