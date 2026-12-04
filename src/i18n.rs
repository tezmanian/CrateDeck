//! Interface language (German / English).
//!
//! German is the source language: every UI text is written in German in the
//! code. Plain texts go through [`tr`], which looks the German text up in the
//! English table (`i18n_en.rs`) when English is active. Texts with values
//! use [`tf!`], which carries both versions inline (all `format!` features
//! keep working). A unit test scans the sources and fails for any `tr("…")`
//! text without an English entry, so nothing is forgotten.

use std::collections::HashMap;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Available interface languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Lang {
    /// Deutsch.
    #[default]
    #[serde(rename = "de")]
    De,
    /// English.
    #[serde(rename = "en")]
    En,
}

impl Lang {
    /// All languages, in menu order.
    pub const ALL: [Lang; 2] = [Lang::De, Lang::En];

    /// Name of the language in that language.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::De => "Deutsch",
            Lang::En => "English",
        }
    }

    /// Language of the operating system (English unless it is German).
    pub fn system() -> Lang {
        match sys_locale::get_locale() {
            Some(l) if l.to_lowercase().starts_with("de") => Lang::De,
            Some(_) => Lang::En,
            None => Lang::De,
        }
    }
}

/// Activate the chosen language (`None` = system language).
/// `CRATEDECK_LANG=de|en` overrides it (screenshots, tests).
pub fn apply(choice: Option<Lang>) {
    let forced = match std::env::var("CRATEDECK_LANG").ok().as_deref() {
        Some("en") => Some(Lang::En),
        Some("de") => Some(Lang::De),
        _ => None,
    };
    set_lang(forced.or(choice).unwrap_or_else(Lang::system));
}

#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    // Tests run in parallel threads: keep the language per thread there.
    static CURRENT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Switch the interface language (takes effect on the next frame).
pub fn set_lang(l: Lang) {
    #[cfg(not(test))]
    CURRENT.store(l as u8, Ordering::Relaxed);
    #[cfg(test)]
    CURRENT.with(|c| c.set(l as u8));
}

/// Active interface language.
pub fn lang() -> Lang {
    #[cfg(not(test))]
    let v = CURRENT.load(Ordering::Relaxed);
    #[cfg(test)]
    let v = CURRENT.with(|c| c.get());
    match v {
        1 => Lang::En,
        _ => Lang::De,
    }
}

/// Is English active?
pub fn is_en() -> bool {
    lang() == Lang::En
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| super::i18n_en::EN.iter().copied().collect())
}

/// Translate a German UI text into the active language.
pub fn tr(de: &'static str) -> &'static str {
    if is_en() {
        table().get(de).copied().unwrap_or(de)
    } else {
        de
    }
}

/// Translate a German text that is only known at run time (e.g. the name
/// of the silent fallback device reported by the audio engine).
pub fn tr_str(de: &str) -> String {
    if is_en() {
        if let Some(en) = table().get(de) {
            return (*en).to_string();
        }
    }
    de.to_string()
}

/// `format!` with a German and an English template:
/// `tf!("{n} Tracks ausgewählt", "{n} tracks selected")`.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() {
            format!($en $(, $arg)*)
        } else {
            format!($de $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All string literals passed to `tr(...)` in the sources.
    fn tr_literals() -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs")
                    || p.file_name()
                        .is_some_and(|n| n == "i18n.rs" || n == "i18n_en.rs")
                {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                let mut rest = src.as_str();
                while let Some(i) = rest.find("tr(") {
                    // Skip identifiers ending in "tr" (e.g. `attr("`).
                    let before = rest[..i].chars().last();
                    // rustfmt may break the line after `tr(`.
                    let after = &rest[i + 3..];
                    let trimmed = after.trim_start();
                    if !trimmed.starts_with('"') {
                        rest = after;
                        continue;
                    }
                    let start = i + 3 + (after.len() - trimmed.len()) + 1;
                    let body = &rest[start..];
                    let mut end = 0;
                    let mut esc = false;
                    for (k, c) in body.char_indices() {
                        if esc {
                            esc = false;
                        } else if c == '\\' {
                            esc = true;
                        } else if c == '"' {
                            end = k;
                            break;
                        }
                    }
                    if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        out.push((p.display().to_string(), unescape(&body[..end])));
                    }
                    rest = &body[end..];
                }
            }
        }
        out
    }

    /// Resolve the escapes used in the sources (`\"`, `\n`, line continuations).
    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('\'') => out.push('\''),
                Some('\n') | Some('\r') => {
                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                        chars.next();
                    }
                }
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => {}
            }
        }
        out
    }

    #[test]
    fn every_text_has_an_english_translation() {
        let lits = tr_literals();
        assert!(lits.len() > 100, "scanner found only {} texts", lits.len());
        let missing: Vec<String> = lits
            .iter()
            .filter(|(_, de)| !table().contains_key(de.as_str()))
            .map(|(f, de)| format!("{f}: {de:?}"))
            .collect();
        assert!(
            missing.is_empty(),
            "{} Texte ohne englische Übersetzung:\n{}",
            missing.len(),
            missing.join("\n")
        );
    }

    #[test]
    fn switching_language() {
        set_lang(Lang::En);
        assert_eq!(tr("Einstellungen"), "Settings");
        let n = 3;
        assert_eq!(tf!("{n} Treffer", "{n} results"), "3 results");
        set_lang(Lang::De);
        assert_eq!(tr("Einstellungen"), "Einstellungen");
        assert_eq!(tf!("{n} Treffer", "{n} results"), "3 Treffer");
    }
}
