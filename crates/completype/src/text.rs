//! Text normalisation, matching Python's `str.lower`, `str.strip` and `str.split`.

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// How texts and queries are normalised beyond lowercasing; part of a segment's build options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Fold {
    /// Lowercase only.
    #[default]
    None,
    /// Also compatibility forms (NFKD) and accents removed: "Café" matches "cafe", "ﬁ" matches "fi".
    Accents,
}

impl Fold {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Accents => 1,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::None),
            1 => Some(Self::Accents),
            _ => None,
        }
    }
}

/// [`lower`], then folded as `fold` says. Spaces are kept, so words split where the input's do.
pub(crate) fn normalize(s: &str, fold: Fold) -> String {
    let mut out = String::new();
    normalize_into(s, fold, &mut out);
    out
}

/// [`normalize`] into `out`, reusing its buffer.
pub(crate) fn normalize_into(s: &str, fold: Fold, out: &mut String) {
    if fold == Fold::None || s.is_ascii() {
        return lower_into(s, out);
    }
    out.clear();
    for c in s.chars() {
        fold_char(c, out);
    }
}

/// Appends `c` lowercased, decomposed and without accents.
fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() || is_space(c) {
        return out.push(c.to_ascii_lowercase());
    }
    for l in c.to_lowercase() {
        decompose_compatible(l, |d| {
            if is_combining_mark(d) || is_space(d) {
                return;
            }
            for x in d.to_lowercase() {
                match x {
                    'ø' => out.push('o'),
                    'ł' => out.push('l'),
                    'đ' | 'ð' => out.push('d'),
                    'ħ' => out.push('h'),
                    'ı' => out.push('i'),
                    'ς' => out.push('σ'),
                    'ß' => out.push_str("ss"),
                    'æ' => out.push_str("ae"),
                    'œ' => out.push_str("oe"),
                    'þ' => out.push_str("th"),
                    x => out.push(x),
                }
            }
        });
    }
}

/// Byte length of the shortest prefix of `word` whose normalised form has at least `chars` chars.
pub(crate) fn prefix_bytes(word: &str, chars: usize, fold: Fold) -> usize {
    if fold == Fold::None || word.is_ascii() {
        return word
            .char_indices()
            .nth(chars)
            .map_or(word.len(), |(i, _)| i);
    }
    let mut folded = String::new();
    for (i, c) in word.char_indices() {
        if folded.chars().count() >= chars {
            return i;
        }
        fold_char(c, &mut folded);
    }
    word.len()
}

/// Python's `str.isspace`: Unicode White_Space plus the ASCII separators U+001C..U+001F.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

pub(crate) fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// [`lower`] into `out`, reusing its buffer.
pub(crate) fn lower_into(s: &str, out: &mut String) {
    out.clear();
    if s.is_ascii() {
        out.push_str(s);
        out.make_ascii_lowercase();
    } else {
        out.push_str(&s.to_lowercase());
    }
}

pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_space).filter(|w| !w.is_empty())
}

pub(crate) fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// The name in `names` closest to `name`, ignoring case, if it is a plausible typo of it.
pub(crate) fn closest<'a>(name: &str, names: &'a [String]) -> Option<&'a str> {
    let wanted: Vec<char> = lower(name).chars().collect();
    let budget = (wanted.len() / 4).clamp(1, 3);
    names
        .iter()
        .map(|n| {
            (
                edit_distance(&wanted, &lower(n).chars().collect::<Vec<_>>()),
                n,
            )
        })
        .filter(|&(d, _)| d <= budget)
        .min_by_key(|&(d, _)| d)
        .map(|(_, n)| n.as_str())
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_python() {
        let got: Vec<_> = words("  a\u{1f}b\u{a0}c\t d ").collect();
        assert_eq!(got, ["a", "b", "c", "d"]);
        assert_eq!(strip("\u{1c} x y \n"), "x y");
    }

    #[test]
    fn folds_accents_and_compatibility_forms() {
        let f = |s| normalize(s, Fold::Accents);
        assert_eq!(f("Café CRÈME"), "cafe creme");
        assert_eq!(f("ﬁle Ｗｉｄｅ"), "file wide");
        assert_eq!(f("Straße Øresund Łódź"), "strasse oresund lodz");
        assert_eq!(f("İstanbul ΟΔΟΣ"), "istanbul οδοσ");
        assert_eq!(f("a\u{a0}b"), "a\u{a0}b");
        assert_eq!(normalize("Café", Fold::None), "café");
    }

    #[test]
    fn folded_prefixes_map_to_source_bytes() {
        assert_eq!(prefix_bytes("Straße", 5, Fold::Accents), "Straß".len());
        assert_eq!(prefix_bytes("Straße", 6, Fold::Accents), "Straß".len());
        assert_eq!(prefix_bytes("café", 4, Fold::Accents), "café".len());
        assert_eq!(prefix_bytes("café", 3, Fold::None), 3);
    }

    #[test]
    fn lowercases_unicode() {
        assert_eq!(lower("ÄRZTE İ ΟΔΟΣ"), "ärzte i̇ οδος");
        assert_eq!(char_len("ärzte"), 5);
    }
}
