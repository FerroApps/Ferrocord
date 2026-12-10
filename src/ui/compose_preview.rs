//! Markdown preview inside the message box: a `text_editor` highlighter
//! that draws bold, italic, headings and code as they are typed. The marks
//! stay visible, as in the official client.

use std::ops::Range;

use iced::advanced::text::highlighter::{Format, Highlighter};
use iced::{Font, Theme};

use super::theme::{INTER_BOLD, INTER_ITALIC, MONO};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bold,
    Italic,
    Code,
}

/// The font of a highlighted run.
pub fn format(kind: &Kind, _theme: &Theme) -> Format<Font> {
    Format {
        color: None,
        font: Some(match kind {
            Kind::Bold => INTER_BOLD,
            Kind::Italic => INTER_ITALIC,
            Kind::Code => MONO,
        }),
    }
}

/// The format when the preview is turned off: the box's own font.
pub fn plain(_kind: &Kind, _theme: &Theme) -> Format<Font> {
    Format {
        color: None,
        font: None,
    }
}

/// The runs of one line; `fenced` says whether a code block is open before
/// it and is updated for the next one.
pub fn runs(line: &str, fenced: &mut bool) -> Vec<(Range<usize>, Kind)> {
    let fences = line.matches("```").count();
    if *fenced || fences > 0 {
        if fences % 2 == 1 {
            *fenced = !*fenced;
        }
        return vec![(0..line.len(), Kind::Code)];
    }
    if ["# ", "## ", "### "].iter().any(|h| line.starts_with(h)) {
        return vec![(0..line.len(), Kind::Bold)];
    }
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        let marks: &[(&str, Kind)] = &[
            ("`", Kind::Code),
            ("**", Kind::Bold),
            ("*", Kind::Italic),
            ("_", Kind::Italic),
        ];
        // `snake_case` is not italic.
        let inside_word = c == '_'
            && line[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let found = marks.iter().filter(|_| !inside_word).find_map(|(m, kind)| {
            let body = rest.strip_prefix(m)?;
            let end = body.find(m).filter(|e| *e > 0)?;
            Some((m.len() * 2 + end, *kind))
        });
        match found {
            Some((len, kind)) => {
                out.push((at..at + len, kind));
                at += len;
            }
            None => at += c.len_utf8(),
        }
    }
    out
}

/// Keeps, per line, whether a code block was open before it.
pub struct Preview {
    fenced: Vec<bool>,
    line: usize,
}

impl Highlighter for Preview {
    type Settings = ();
    type Highlight = Kind;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Kind)>;

    fn new(_settings: &()) -> Self {
        Self {
            fenced: vec![false],
            line: 0,
        }
    }

    fn update(&mut self, _settings: &()) {}

    fn change_line(&mut self, line: usize) {
        self.line = self.line.min(line).min(self.fenced.len() - 1);
        self.fenced.truncate(self.line + 1);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let mut fenced = self.fenced.get(self.line).copied().unwrap_or(false);
        let out = runs(line, &mut fenced);
        self.line += 1;
        self.fenced.truncate(self.line);
        self.fenced.push(fenced);
        out.into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_marks() {
        let mut f = false;
        assert_eq!(
            runs("a **b** *c* `d` snake_case_x", &mut f),
            [
                (2..7, Kind::Bold),
                (8..11, Kind::Italic),
                (12..15, Kind::Code)
            ]
        );
        assert!(runs("2 * 3", &mut f).is_empty());
    }

    #[test]
    fn code_blocks_span_lines() {
        let mut h = Preview::new(&());
        assert_eq!(h.highlight_line("```rs").len(), 1);
        assert_eq!(h.highlight_line("**x**").next(), Some((0..5, Kind::Code)));
        h.highlight_line("```");
        assert_eq!(h.highlight_line("**x**").next(), Some((0..5, Kind::Bold)));
        // Editing the second line replays from it.
        h.change_line(1);
        assert_eq!(h.current_line(), 1);
        assert_eq!(h.highlight_line("y").next(), Some((0..1, Kind::Code)));
    }
}
