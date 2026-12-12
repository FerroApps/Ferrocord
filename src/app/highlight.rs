//! Syntax colouring of code blocks: a small tokenizer for comments, strings,
//! numbers and keywords of the common languages. Not a parser, on purpose:
//! no grammar files and no large dependency.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Keyword,
    Text,
    Number,
    Comment,
    Added,
    Removed,
}

/// Longer blocks stay uncoloured (the view rebuilds every frame).
const MAX_BYTES: usize = 8 * 1024;

struct Language {
    names: &'static [&'static str],
    keywords: &'static str,
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
}

const C_LIKE: &[char] = &['"', '\''];

const LANGUAGES: &[Language] = &[
    Language {
        names: &["rs", "rust"],
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        // A quote also starts a lifetime, so only strings are coloured.
        quotes: &['"'],
    },
    Language {
        names: &["py", "python"],
        keywords: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield self",
        line_comments: &["#"],
        block_comment: None,
        quotes: C_LIKE,
    },
    Language {
        names: &["js", "javascript", "ts", "typescript", "jsx", "tsx"],
        keywords: "abstract any as async await boolean break case catch class const continue default delete do else enum export extends false finally for from function if implements import in instanceof interface let new null number of private public readonly return static string super switch this throw true try type typeof undefined var void while yield",
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        quotes: &['"', '\'', '`'],
    },
    Language {
        names: &[
            "c", "h", "cpp", "c++", "hpp", "cs", "csharp", "java", "kt", "kotlin", "go", "swift",
            "php",
        ],
        keywords: "auto bool break byte case catch char class const continue default defer do double else enum extends false final float for fun func go if import int interface long namespace new nil null override package private protected public return short sizeof static struct super switch template this throw true try typedef union unsigned using val var virtual void volatile while",
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        quotes: C_LIKE,
    },
    Language {
        names: &["sh", "bash", "shell", "zsh", "ps1", "powershell"],
        keywords: "case do done echo elif else esac exit export fi for foreach function if in local param return then until while",
        line_comments: &["#"],
        block_comment: None,
        quotes: C_LIKE,
    },
    Language {
        names: &["json"],
        keywords: "true false null",
        line_comments: &[],
        block_comment: None,
        quotes: &['"'],
    },
    Language {
        names: &["toml", "yaml", "yml", "ini", "conf", "cfg"],
        keywords: "true false null yes no on off",
        line_comments: &["#"],
        block_comment: None,
        quotes: C_LIKE,
    },
    Language {
        names: &["sql"],
        keywords: "add alter and as asc between by create delete desc distinct drop from group having in index inner insert into is join left like limit not null on or order outer primary right select set table union update values where ADD ALTER AND AS ASC BETWEEN BY CREATE DELETE DESC DISTINCT DROP FROM GROUP HAVING IN INDEX INNER INSERT INTO IS JOIN LEFT LIKE LIMIT NOT NULL ON OR ORDER OUTER PRIMARY RIGHT SELECT SET TABLE UNION UPDATE VALUES WHERE",
        line_comments: &["--"],
        block_comment: Some(("/*", "*/")),
        quotes: C_LIKE,
    },
    Language {
        names: &["lua"],
        keywords: "and break do else elseif end false for function if in local nil not or repeat return then true until while",
        line_comments: &["--"],
        block_comment: None,
        quotes: C_LIKE,
    },
    Language {
        names: &["css", "html", "xml", "svg"],
        keywords: "",
        line_comments: &[],
        block_comment: Some(("<!--", "-->")),
        quotes: C_LIKE,
    },
];

/// `code` cut into coloured pieces that join back into `code`. `None` for an
/// unknown or missing language, or a very long block.
pub fn highlight<'a>(code: &'a str, lang: Option<&str>) -> Option<Vec<(Kind, &'a str)>> {
    let lang = lang?.to_ascii_lowercase();
    if code.len() > MAX_BYTES {
        return None;
    }
    if lang == "diff" || lang == "patch" {
        return Some(diff(code));
    }
    let l = LANGUAGES
        .iter()
        .find(|l| l.names.contains(&lang.as_str()))?;
    let mut out: Vec<(Kind, &str)> = Vec::new();
    // Start of the plain run not yet pushed.
    let mut plain = 0;
    let mut at = 0;
    while at < code.len() {
        let rest = &code[at..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        let (kind, len) = if l.line_comments.iter().any(|c| rest.starts_with(c)) {
            (Kind::Comment, rest.find('\n').unwrap_or(rest.len()))
        } else if let Some((open, close)) = l.block_comment.filter(|(o, _)| rest.starts_with(o)) {
            let len = rest[open.len()..]
                .find(close)
                .map_or(rest.len(), |i| open.len() + i + close.len());
            (Kind::Comment, len)
        } else if l.quotes.contains(&first) {
            (Kind::Text, quoted(rest, first))
        } else if first.is_alphanumeric() || first == '_' {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let word = &rest[..len];
            if first.is_ascii_digit() {
                (Kind::Number, len)
            } else if l.keywords.split(' ').any(|k| k == word) {
                (Kind::Keyword, len)
            } else {
                // A plain word: skip it whole.
                at += len;
                continue;
            }
        } else {
            at += first.len_utf8();
            continue;
        };
        if plain < at {
            out.push((Kind::Plain, &code[plain..at]));
        }
        out.push((kind, &code[at..at + len]));
        at += len;
        plain = at;
    }
    if plain < code.len() {
        out.push((Kind::Plain, &code[plain..]));
    }
    Some(out)
}

/// Length of the string starting at `rest` (to its closing quote, the end of
/// the line for an unclosed one; backquoted strings may span lines).
fn quoted(rest: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return i + c.len_utf8();
        } else if c == '\n' && quote != '`' {
            return i;
        }
    }
    rest.len()
}

fn diff(code: &str) -> Vec<(Kind, &str)> {
    code.split_inclusive('\n')
        .map(|line| {
            let kind = match line.chars().next() {
                Some('+') => Kind::Added,
                Some('-') => Kind::Removed,
                Some('@') => Kind::Comment,
                _ => Kind::Plain,
            };
            (kind, line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(code: &str, lang: &str, kind: Kind) -> Vec<String> {
        highlight(code, Some(lang))
            .unwrap()
            .into_iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, s)| s.to_owned())
            .collect()
    }

    #[test]
    fn rust_keywords_strings_numbers_and_comments() {
        let code = "let x = \"a // b\"; // note\nfn f<'a>() -> u32 { 42 }";
        assert_eq!(of(code, "rs", Kind::Keyword), ["let", "fn"]);
        assert_eq!(of(code, "Rust", Kind::Text), ["\"a // b\""]);
        assert_eq!(of(code, "rs", Kind::Comment), ["// note"]);
        assert_eq!(of(code, "rs", Kind::Number), ["42"]);
    }

    #[test]
    fn the_pieces_join_back_into_the_code() {
        for (code, lang) in [
            ("def f():\n  return 'ñ\\'' # é", "py"),
            ("/* open", "js"),
            ("\"unclosed\nnext", "c"),
            ("+a\n-b\n c", "diff"),
            ("x = `multi\nline`", "ts"),
        ] {
            let joined: String = highlight(code, Some(lang))
                .unwrap()
                .iter()
                .map(|(_, s)| *s)
                .collect();
            assert_eq!(joined, code);
        }
    }

    #[test]
    fn unknown_or_huge_blocks_stay_plain() {
        assert!(highlight("x", None).is_none());
        assert!(highlight("x", Some("brainfuck")).is_none());
        assert!(highlight(&"a".repeat(MAX_BYTES + 1), Some("rs")).is_none());
    }
}
