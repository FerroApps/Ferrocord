//! The preview of a text attachment: fetched only when asked for, and only
//! the first lines are kept.

use std::collections::HashMap;

use iced::Task;

use super::{App, Done, Message};
use crate::i18n::tr;
use crate::net::model::{Attachment, Snowflake};

/// Largest file offered for preview.
pub const MAX_BYTES: u64 = 512 * 1024;
const MAX_LINES: usize = 40;
const MAX_LINE_CHARS: usize = 200;
/// Previews kept; opening one more closes them all.
const MAX_OPEN: usize = 16;

/// Extensions shown as text even when Discord sends no `text/*` type.
const EXTENSIONS: &[&str] = &[
    "txt", "md", "log", "json", "toml", "yaml", "yml", "xml", "csv", "ini", "cfg", "conf", "rs",
    "py", "js", "ts", "jsx", "tsx", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "rb", "php",
    "sh", "bat", "ps1", "html", "css", "sql", "lua", "diff", "patch",
];

/// The lower-case extension of `name` ("" without one).
pub fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn previewable(a: &Attachment) -> bool {
    let text_type = a
        .content_type
        .as_deref()
        .is_some_and(|c| c.starts_with("text/"));
    a.size <= MAX_BYTES && (text_type || EXTENSIONS.contains(&extension(&a.filename).as_str()))
}

#[derive(Clone, PartialEq, Eq)]
pub enum Preview {
    Loading,
    Ready { text: String, truncated: bool },
    Failed(&'static str),
}

pub type Previews = HashMap<Snowflake, Preview>;

/// The first lines of a file; `Failed` for something that is not text.
pub fn excerpt(bytes: &[u8]) -> Preview {
    if bytes.contains(&0) {
        return Preview::Failed(tr("This file is not text."));
    }
    let whole = String::from_utf8_lossy(bytes);
    let mut truncated = false;
    let mut lines = whole.lines();
    let kept: Vec<String> = lines
        .by_ref()
        .take(MAX_LINES)
        .map(|l| {
            let line: String = l.chars().take(MAX_LINE_CHARS).collect();
            truncated |= line.len() < l.len();
            line.replace('\t', "    ")
        })
        .collect();
    truncated |= lines.next().is_some();
    Preview::Ready {
        text: kept.join("\n"),
        truncated,
    }
}

impl App {
    /// Opens or closes the preview of `a`.
    pub(super) fn toggle_preview(&mut self, a: Attachment) -> Task<Message> {
        if self.previews.remove(&a.id).is_some() {
            return Task::none();
        }
        if self.previews.len() >= MAX_OPEN {
            self.previews.clear();
        }
        if self.cfg.mock {
            self.previews
                .insert(a.id, excerpt(b"fn main() {\n    println!(\"mock\");\n}\n"));
            return Task::none();
        }
        self.previews.insert(a.id, Preview::Loading);
        let rest = self.rest.clone();
        let id = a.id;
        Task::perform(
            async move {
                rest.fetch_bytes_capped(&a.url, MAX_BYTES as usize)
                    .await
                    .map_err(|e| tracing::warn!(error = %e, "text preview failed"))
                    .ok()
            },
            move |bytes| Message::Done(Done::Preview(id, bytes)),
        )
    }

    pub(super) fn on_preview(&mut self, id: Snowflake, bytes: Option<Vec<u8>>) {
        // Closed while loading: stay closed.
        if let Some(p) = self.previews.get_mut(&id) {
            *p = match bytes {
                Some(b) => excerpt(&b),
                None => Preview::Failed(tr("The preview could not be loaded.")),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_files_are_cut_to_their_first_lines() {
        let text = (0..100).map(|i| format!("line {i}\n")).collect::<String>();
        let Preview::Ready { text, truncated } = excerpt(text.as_bytes()) else {
            panic!("text");
        };
        assert_eq!(text.lines().count(), MAX_LINES);
        assert!(truncated);
        assert!(matches!(
            excerpt(b"a\tb"),
            Preview::Ready {
                truncated: false,
                ..
            }
        ));
    }

    #[test]
    fn binary_files_are_not_shown() {
        assert!(matches!(excerpt(b"PK\0\x03"), Preview::Failed(_)));
    }

    #[test]
    fn extensions_are_case_insensitive() {
        assert_eq!(extension("Main.RS"), "rs");
        assert_eq!(extension("README"), "");
    }
}
