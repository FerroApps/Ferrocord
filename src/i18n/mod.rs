//! UI translations: English (the source language, the strings in the code)
//! and Spanish (`es.rs`, the catalog).
//!
//! Views call [`tr`] on a string literal and get the translation for the
//! current language; [`trf`] fills `{name}` placeholders in a translated
//! template. The current language lives in a global, set once at boot
//! ([`set_lang`]) and again whenever the user changes the app language.
//! See `docs/architecture.md` (i18n) for how to add a string.

mod es;

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// A language the UI can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Es,
}

/// The user's choice in Settings: follow the system or force a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangPref {
    #[default]
    System,
    En,
    Es,
}

impl Lang {
    /// Short code, also the value passed to helper processes (`FERRO_LANG`).
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }
}

/// Current language as an index: 0 = English, 1 = Spanish.
static LANG: AtomicU8 = AtomicU8::new(0);

/// The language the UI draws in right now.
pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Es,
        _ => Lang::En,
    }
}

/// Switches the UI language. Views read it on their next build, so the
/// change is live.
pub fn set_lang(lang: Lang) {
    let v = match lang {
        Lang::En => 0,
        Lang::Es => 1,
    };
    LANG.store(v, Ordering::Relaxed);
}

/// The language a preference resolves to right now.
pub fn resolve(pref: LangPref) -> Lang {
    match pref {
        LangPref::System => system_lang(),
        LangPref::En => Lang::En,
        LangPref::Es => Lang::Es,
    }
}

/// Sets the current language from a preference and returns it.
pub fn apply(pref: LangPref) -> Lang {
    let lang = resolve(pref);
    set_lang(lang);
    lang
}

/// The language of the operating system's user locale.
///
/// Order: `FERRO_LANG` (`es` / `en`, used by screenshots and tests), then
/// the first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG`, then the Windows
/// user locale (`GetUserDefaultLocaleName`). Anything starting with `es` is
/// Spanish; everything else falls back to English.
pub fn system_lang() -> Lang {
    if let Some(l) = std::env::var("FERRO_LANG")
        .ok()
        .as_deref()
        .and_then(lang_from_tag)
    {
        return l;
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var)
            && !v.is_empty()
        {
            return lang_from_tag(&v).unwrap_or(Lang::En);
        }
    }
    #[cfg(windows)]
    if let Some(tag) = windows_locale() {
        return lang_from_tag(&tag).unwrap_or(Lang::En);
    }
    Lang::En
}

/// `es_ES.UTF-8`, `es-MX`, `es` → Spanish; `en…` → English; otherwise `None`.
fn lang_from_tag(tag: &str) -> Option<Lang> {
    let t = tag.trim().to_ascii_lowercase();
    if t.starts_with("es") {
        Some(Lang::Es)
    } else if t.starts_with("en") || t.starts_with('c') || t.starts_with("posix") {
        Some(Lang::En)
    } else {
        None
    }
}

/// The Windows user locale name, e.g. `es-ES`.
#[cfg(windows)]
fn windows_locale() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let len = i32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is valid for `len` UTF-16 units; the call writes at most
    // that many, including the terminating NUL.
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), len) };
    let n = usize::try_from(n).ok()?;
    if n <= 1 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n - 1]))
}

fn es_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| es::ES.iter().copied().collect())
}

/// The text of `s` in `lang`: the source itself for English, the catalog
/// entry for Spanish, and the source again when no entry exists.
fn translate(lang: Lang, s: &'static str) -> &'static str {
    match lang {
        Lang::En => s,
        Lang::Es => es_map().get(s).copied().unwrap_or(s),
    }
}

/// Translates an English UI string literal into the current language.
pub fn tr(s: &'static str) -> &'static str {
    translate(lang(), s)
}

/// Fills `{name}` placeholders of a (translated) template with `args`.
///
/// Use it for sentences with values, e.g.
/// `trf(tr("Delete {count} messages?"), &[("count", &n)])`. Placeholders
/// without an argument are left as written.
pub fn trf(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if is_placeholder(&after[..close]) => {
                let name = &after[..close];
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(&v.to_string()),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `{name}` placeholder names: identifiers only.
fn is_placeholder(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The placeholder names of a template, in order of appearance.
#[cfg(test)]
fn placeholders(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if is_placeholder(&after[..close]) => {
                out.push(&after[..close]);
                rest = &after[close + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    #[test]
    fn catalog_has_no_duplicate_keys() {
        let mut seen = HashSet::new();
        for (k, _) in es::ES {
            assert!(seen.insert(*k), "duplicate catalog key: {k:?}");
        }
    }

    #[test]
    fn catalog_has_no_empty_entries() {
        for (k, v) in es::ES {
            assert!(!k.is_empty(), "empty source key");
            assert!(!v.trim().is_empty(), "empty translation for {k:?}");
        }
    }

    #[test]
    fn placeholders_match_between_source_and_translation() {
        for (k, v) in es::ES {
            let mut a = placeholders(k);
            let mut b = placeholders(v);
            a.sort_unstable();
            b.sort_unstable();
            assert_eq!(a, b, "placeholders differ for {k:?} -> {v:?}");
        }
    }

    #[test]
    fn english_is_the_source_text() {
        assert_eq!(translate(Lang::En, "Mute"), "Mute");
    }

    #[test]
    fn missing_spanish_falls_back_to_source() {
        assert_eq!(
            translate(Lang::Es, "no such key for tests"),
            "no such key for tests"
        );
    }

    #[test]
    fn spanish_uses_the_catalog() {
        let (k, v) = es::ES[0];
        assert_eq!(translate(Lang::Es, k), v);
    }

    #[test]
    fn trf_fills_named_placeholders() {
        let n = 3;
        let name = "Ana";
        assert_eq!(
            trf(
                "{name} sent {count} files",
                &[("count", &n), ("name", &name)]
            ),
            "Ana sent 3 files"
        );
        assert_eq!(trf("{missing} and {", &[]), "{missing} and {");
    }

    #[test]
    fn lang_tags_resolve() {
        assert_eq!(lang_from_tag("es_ES.UTF-8"), Some(Lang::Es));
        assert_eq!(lang_from_tag("es-MX"), Some(Lang::Es));
        assert_eq!(lang_from_tag("en_US"), Some(Lang::En));
        assert_eq!(lang_from_tag("C.UTF-8"), Some(Lang::En));
        assert_eq!(lang_from_tag("fr_FR"), None);
    }

    /// Every `tr("…")` literal in the crate must have a catalog entry, so a
    /// new untranslated string fails CI.
    #[test]
    fn every_tr_literal_is_in_the_catalog() {
        let keys: HashSet<&str> = es::ES.iter().map(|(k, _)| *k).collect();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&root, &mut files);
        let mut missing = Vec::new();
        for file in files {
            if file.ends_with("i18n/mod.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for lit in tr_literals(&text) {
                if !keys.contains(lit) {
                    missing.push(format!("{}: {lit:?}", file.display()));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "untranslated tr() strings (add them to src/i18n/es.rs):\n{}",
            missing.join("\n")
        );
    }

    fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_rs(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// The literal arguments of `tr("…")` calls in `text` (escape-free ones).
    fn tr_literals(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find("tr(\"") {
            let boundary = rest[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let start = at + 4;
            let body = &rest[start..];
            if let Some(end) = body.find('"') {
                let lit = &body[..end];
                if boundary && !lit.contains('\\') {
                    out.push(lit);
                }
                rest = &body[end..];
            } else {
                break;
            }
        }
        out
    }
}
