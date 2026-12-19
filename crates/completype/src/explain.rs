//! Why a completion matched: which query word met which word of the text, and at what cost.

use crate::text::{self, Fold};

/// How a completion's text met the query, for callers that check matches strictly.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MatchDetails {
    /// The text the query was compared with: the document's text, or the alias that matched.
    pub matched: String,
    /// One entry per query word, in query order.
    pub words: Vec<WordMatch>,
    /// Words of `matched` that no query word met, in text order.
    pub unmatched: Vec<String>,
    /// The text-match score, before fusion with the embedding score.
    pub lexical_score: Option<f64>,
    /// The embedding score, an inner product, when the query carried a vector.
    pub semantic_score: Option<f64>,
}

impl MatchDetails {
    /// Edits summed over the query words that met a word.
    pub fn edits(&self) -> usize {
        self.words.iter().map(|w| usize::from(w.edits)).sum()
    }

    /// Whether every query word met a word of `matched`.
    pub fn all_words_matched(&self) -> bool {
        self.words.iter().all(|w| w.word.is_some())
    }
}

/// One query word and the word of the matched text it met, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WordMatch {
    pub query: String,
    /// The word met, as written in the text; run-together input meets several, joined by spaces.
    pub word: Option<String>,
    /// Edits between the query word and the word, or the word's start when `prefix`.
    pub edits: u8,
    /// Whether the query word met only the start of `word`.
    pub prefix: bool,
}

/// Words of `text` as written, without surrounding punctuation, with their lowercase forms.
#[cfg_attr(not(feature = "store"), allow(dead_code))]
fn words(text: &str, fold: Fold) -> Vec<(&str, String)> {
    text::words(text)
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(|w| (w, text::normalize(w, fold)))
        .collect()
}

/// Aligns each word of `query` with a distinct word of `text`: equal words first, then word
/// starts, then corrections within `max_edits`, then run-together words.
#[cfg_attr(not(feature = "store"), allow(dead_code))]
pub(crate) fn explain(
    text: &str,
    query: &str,
    max_edits: usize,
    fold: Fold,
) -> (Vec<WordMatch>, Vec<String>) {
    let candidates = words(text, fold);
    let lower = text::normalize(query, fold);
    let query: Vec<&str> = text::words(&lower).collect();
    let mut used = vec![false; candidates.len()];
    let mut out: Vec<Option<WordMatch>> = vec![None; query.len()];
    let meet = |q: usize, i: usize, edits: usize, prefix: bool| {
        Some(WordMatch {
            query: query[q].to_owned(),
            word: Some(candidates[i].0.to_owned()),
            edits: edits.min(u8::MAX as usize) as u8,
            prefix,
        })
    };
    // Equal words before word starts, so "novo" in "Novo Nordisk" never takes a longer word.
    for (q, word) in query.iter().enumerate() {
        if let Some(i) = (0..candidates.len()).find(|&i| !used[i] && candidates[i].1 == *word) {
            used[i] = true;
            out[q] = meet(q, i, 0, false);
        }
    }
    for (q, word) in query.iter().enumerate() {
        if out[q].is_some() {
            continue;
        }
        if let Some(i) =
            (0..candidates.len()).find(|&i| !used[i] && candidates[i].1.starts_with(word))
        {
            used[i] = true;
            out[q] = meet(q, i, 0, true);
        }
    }
    for (q, word) in query.iter().enumerate() {
        if out[q].is_some() {
            continue;
        }
        let chars = text::char_len(word);
        // Short words would meet almost anything within a few edits.
        let budget = max_edits.min(chars / 3);
        if budget == 0 {
            continue;
        }
        let distance = |w: &str| rapidfuzz::distance::osa::distance(word.chars(), w.chars());
        let best = (0..candidates.len())
            .filter(|&i| !used[i])
            .filter_map(|i| {
                let whole = distance(&candidates[i].1);
                let head: String = candidates[i].1.chars().take(chars).collect();
                let start = distance(&head);
                let (edits, prefix) = if start < whole {
                    (start, true)
                } else {
                    (whole, false)
                };
                (edits <= budget).then_some((edits, prefix, i))
            })
            .min_by_key(|&(edits, prefix, i)| (edits, prefix, i));
        if let Some((edits, prefix, i)) = best {
            used[i] = true;
            out[q] = meet(q, i, edits, prefix);
        }
    }
    let mut details: Vec<WordMatch> = Vec::with_capacity(query.len());
    for (q, word) in query.iter().enumerate() {
        if let Some(found) = out[q].take() {
            details.push(found);
            continue;
        }
        details.push(WordMatch {
            query: (*word).to_owned(),
            word: run_together(word, &candidates, &mut used),
            edits: 0,
            prefix: false,
        });
    }
    let unmatched = (0..candidates.len())
        .filter(|&i| !used[i])
        .map(|i| candidates[i].0.to_owned())
        .collect();
    (details, unmatched)
}

/// Consecutive unused words that spell out `word`, such as "data science" for "datascience".
#[cfg_attr(not(feature = "store"), allow(dead_code))]
fn run_together(word: &str, candidates: &[(&str, String)], used: &mut [bool]) -> Option<String> {
    'starts: for start in 0..candidates.len() {
        let mut rest = word;
        let mut end = start;
        while end < candidates.len() && !used[end] && !rest.is_empty() {
            let w = candidates[end].1.as_str();
            if let Some(after) = rest.strip_prefix(w) {
                rest = after;
            } else if w.starts_with(rest) {
                rest = "";
            } else {
                continue 'starts;
            }
            end += 1;
        }
        if rest.is_empty() && end - start > 1 {
            used[start..end].iter_mut().for_each(|u| *u = true);
            let met: Vec<&str> = candidates[start..end].iter().map(|c| c.0).collect();
            return Some(met.join(" "));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    type Met = (Option<String>, u8, bool);

    fn met(text: &str, query: &str) -> (Vec<Met>, Vec<String>) {
        let (words, unmatched) = explain(text, query, 2, Fold::None);
        let words = words
            .into_iter()
            .map(|w| (w.word, w.edits, w.prefix))
            .collect();
        (words, unmatched)
    }

    fn word(w: &str, edits: u8, prefix: bool) -> Met {
        (Some(w.to_owned()), edits, prefix)
    }

    #[test]
    fn extra_words_of_the_text_are_unmatched() {
        assert_eq!(
            met("Novo Nordisk Foundation", "novo nordisk"),
            (
                vec![word("Novo", 0, false), word("Nordisk", 0, false)],
                vec!["Foundation".to_owned()]
            )
        );
        assert_eq!(
            met("Lufthansa Cargo – Frankfurt", "Lufthansa").1,
            vec!["Cargo".to_owned(), "Frankfurt".to_owned()]
        );
    }

    #[test]
    fn corrections_carry_their_edits() {
        assert_eq!(
            met("Halverson", "halvorsen").0,
            vec![word("Halverson", 2, false)]
        );
        assert_eq!(
            met("Tarek Rahman,", "tareq rah").0,
            vec![word("Tarek", 1, false), word("Rahman", 0, true),]
        );
        assert_eq!(
            met("Rahman, Tarek", "rahman").0,
            vec![word("Rahman", 0, false),]
        );
    }

    #[test]
    fn equal_words_win_over_word_starts() {
        assert_eq!(
            met("Continental Airlines Continental", "continental").1,
            vec!["Airlines".to_owned(), "Continental".to_owned()]
        );
        assert_eq!(met("Varga Vargas", "vargas").1, vec!["Varga".to_owned()]);
    }

    #[test]
    fn unmatched_query_words_and_run_together_input() {
        assert_eq!(
            met("Data Science", "datascience").0,
            vec![word("Data Science", 0, false)]
        );
        let (words, unmatched) = met("Novo Nordisk", "novo bank");
        assert_eq!(words[1], (None, 0, false));
        assert_eq!(unmatched, vec!["Nordisk".to_owned()]);
    }
}
