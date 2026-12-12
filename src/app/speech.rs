//! "Speak Message": text read aloud by the system's own voice, through a
//! child process (no bundled engine): Speech Dispatcher on Linux, `say` on
//! macOS, `System.Speech` on Windows. The text never goes through a shell.

use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use super::markdown::{Block, Inline};

/// The longest text read aloud, in characters.
pub const MAX_CHARS: usize = 4000;

/// The Windows script: reads UTF-8 text from stdin and speaks it at
/// `rate` (-10..=10, 0 is normal).
#[cfg(windows)]
fn script(rate: i16) -> String {
    format!(
        "Add-Type -AssemblyName System.Speech; \
         [Console]::InputEncoding = [System.Text.Encoding]::UTF8; \
         $v = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $v.Rate = {rate}; \
         $v.Speak([Console]::In.ReadToEnd())"
    )
}

/// `percent` of the normal speed on the Windows scale (-10..=10) and on
/// Speech Dispatcher's (-100..=100).
pub fn rate_steps(percent: u8) -> (i16, i16) {
    let offset = i16::from(percent) - 100;
    ((offset / 10).clamp(-10, 10), offset.clamp(-100, 100))
}

fn command(text: &str, percent: u8) -> (Command, Option<String>) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(script(rate_steps(percent).0))
            .creation_flags(CREATE_NO_WINDOW);
        (c, Some(text.to_owned()))
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("say");
        // `say` takes words per minute; 175 is its normal speed.
        let wpm = u32::from(percent) * 175 / 100;
        c.args(["-r", &wpm.to_string(), "-f", "-"]);
        (c, Some(text.to_owned()))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut c = Command::new("spd-say");
        let rate = rate_steps(percent).1.to_string();
        c.args(["--wait", "-r", &rate, "--"]).arg(text);
        (c, None)
    }
}

/// Speaks `text` and returns when it has finished. Dropping the future stops
/// the process.
pub async fn speak(text: String, percent: u8) -> std::io::Result<()> {
    let (mut cmd, input) = command(&text, percent);
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        pipe.write_all(input.as_bytes()).await?;
        // Closing the pipe is the end of the text.
        drop(pipe);
    }
    if child.wait().await?.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("the speech command failed"))
    }
}

/// Silences what is left after the process is gone: Speech Dispatcher keeps
/// speaking when its client dies.
pub async fn cancel() {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = Command::new("spd-say")
            .arg("--cancel")
            .stdin(Stdio::null())
            .status()
            .await;
    }
}

/// A parsed message as it should sound: no markup, mentions by name,
/// spoilers left unsaid.
pub fn plain(blocks: &[Block], mention: &dyn Fn(&Inline) -> Option<String>) -> String {
    fn inline(v: &[Inline], mention: &dyn Fn(&Inline) -> Option<String>, out: &mut String) {
        for i in v {
            match i {
                Inline::Text(t) | Inline::Code(t) => out.push_str(t),
                Inline::Bold(c)
                | Inline::Italic(c)
                | Inline::Underline(c)
                | Inline::Strike(c)
                | Inline::Link { label: c, .. } => inline(c, mention, out),
                Inline::UserMention(_) | Inline::RoleMention(_) | Inline::ChannelMention(_) => {
                    out.push_str(&mention(i).unwrap_or_default());
                }
                Inline::Everyone => out.push_str("@everyone"),
                Inline::Here => out.push_str("@here"),
                Inline::Emoji { name, .. } => out.push_str(name),
                Inline::LineBreak => out.push('\n'),
                Inline::Spoiler(_) | Inline::Timestamp { .. } => {}
            }
        }
    }
    fn block(blocks: &[Block], mention: &dyn Fn(&Inline) -> Option<String>, out: &mut String) {
        for b in blocks {
            match b {
                Block::Paragraph(v) | Block::Heading(_, v) | Block::Subtext(v) => {
                    inline(v, mention, out);
                }
                Block::Quote(inner) => block(inner, mention, out),
                Block::List(items) => {
                    for v in items {
                        inline(v, mention, out);
                        out.push('\n');
                    }
                }
                Block::CodeBlock { code, .. } => out.push_str(code),
            }
            out.push('\n');
        }
    }
    let mut out = String::new();
    block(blocks, mention, &mut out);
    out.trim().chars().take(MAX_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_and_spoilers_are_not_read() {
        let blocks = crate::app::markdown::parse("**hi** ||secret|| [there](https://a.example)");
        let said = plain(&blocks, &|_| None);
        assert!(said.starts_with("hi"), "{said}");
        assert!(said.ends_with("there"), "{said}");
        assert!(
            !said.contains("secret") && !said.contains("https"),
            "{said}"
        );
    }
}
