//! Known callsigns (Super Check Partial) and a scorer that rewards them (T8.3).

use crate::active::ActiveCalls;
use crate::beam::Scorer;
use crate::error::LangError;
use cw_core::token::{token_str, SPACE};
use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

/// Longest line of a callsign file that is kept, in bytes. A callsign has at most about 13
/// characters (`SP/DL1ABC/MM`); 64 leaves room for white space and legacy trailing data.
/// A proposal awaiting the confirmation.
pub const MAX_CALL_LEN: usize = 64;

/// A set of callsigns, sorted, for exact, prefix and pattern lookups.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallBook {
    calls: Vec<String>,
    /// How much each of them weighs ([`CallBook::joined`]); empty in a book without weights.
    weights: Vec<u32>,
    /// Whether each of them stands in the list of the weights itself; empty without weights.
    active: Vec<bool>,
}

impl CallBook {
    /// Reads a `MASTER.SCP` style file: one callsign per line; lines starting with `#`, empty
    /// lines and surrounding white space are ignored; callsigns are made upper case.
    pub fn load(path: &Path) -> Result<Self, LangError> {
        Ok(Self::load_with_release(path)?.0)
    }

    /// The same as [`CallBook::load`], also giving the release of the file (see [`scp_release`]).
    /// The file is read once.
    pub fn load_with_release(path: &Path) -> Result<(Self, Option<String>), LangError> {
        let bytes = cw_core::limits::read_file_capped(path, cw_core::limits::MAX_TEXT_FILE_BYTES)?;
        Ok((Self::from_bytes(&bytes), scp_release(&bytes)))
    }

    /// The same as [`CallBook::load`] for the contents of a file already in memory (web build).
    /// Legacy files may not be UTF-8 (read lossy); Windows tools may put a BOM at the start.
    /// At most [`cw_core::limits::MAX_TEXT_FILE_BYTES`] are used, and a line longer than
    /// [`MAX_CALL_LEN`] is not a callsign and is dropped (the page hands over untrusted bytes).
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let cap = usize::try_from(cw_core::limits::MAX_TEXT_FILE_BYTES).unwrap_or(usize::MAX);
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(cap)]);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        Self::from_calls(
            text.lines()
                .filter(|l| !l.trim_start().starts_with(['#', '!']) && l.len() <= MAX_CALL_LEN)
                .map(str::to_string),
        )
    }

    /// Builds a book from callsigns (trimmed, upper-cased, duplicates and empty ones dropped).
    pub fn from_calls(calls: impl IntoIterator<Item = String>) -> Self {
        let mut v: Vec<String> = calls
            .into_iter()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .collect();
        v.sort();
        v.dedup();
        CallBook {
            calls: v,
            weights: Vec::new(),
            active: Vec::new(),
        }
    }

    /// The callsigns of this book and those of `list`, with the weights of the list; a callsign that only the book has gets
    /// [`ActiveCalls::rest`]. The weights are for the second opinion ([`CallBook::weights`]): the lookups do not know them.
    pub fn joined(&self, list: &ActiveCalls) -> CallBook {
        let mut out = CallBook::default();
        let room = self.len() + list.len();
        (out.calls, out.weights) = (Vec::with_capacity(room), Vec::with_capacity(room));
        let mut put = |call: &str, weight: u32, is_active: bool| {
            out.calls.push(call.to_string());
            out.weights.push(weight);
            out.active.push(is_active);
        };
        let mut own = self.calls.iter().map(String::as_str).peekable();
        for (call, weight) in list.iter() {
            while let Some(c) = own.next_if(|c| *c < call) {
                put(c, list.rest(), false);
            }
            own.next_if_eq(&call);
            put(call, weight, weight > 0);
        }
        own.for_each(|c| put(c, list.rest(), false));
        out
    }

    /// The callsigns that the decoder expects: those with a weight above 0. A callsign of weight 0 (only `MASTER.SCP` has it and the list of
    /// [`CallBook::joined`] says that nobody heard it) is unknown to everything that decides about the text; what only marks and shows takes the whole book.
    /// The book itself, not a copy, when it has no weights or none of them is 0.
    pub fn expected(&self) -> Cow<'_, CallBook> {
        if self.weights.iter().all(|&w| w > 0) {
            return Cow::Borrowed(self);
        }
        let mut out = CallBook::default();
        let kept = self.calls.iter().zip(&self.weights).zip(&self.active);
        for ((call, &weight), &active) in kept.filter(|((_, w), _)| **w > 0) {
            out.calls.push(call.clone());
            out.weights.push(weight);
            out.active.push(active);
        }
        Cow::Owned(out)
    }

    /// The weights of the callsigns, in the order of [`CallBook::iter`]; `None` for a book without weights.
    pub fn weights(&self) -> Option<&[u32]> {
        (!self.weights.is_empty()).then_some(&self.weights)
    }

    /// The callsigns that have a weight of their own in the list of [`CallBook::joined`], in alphabetical order: they were heard in the year of the list. None for a
    /// book without weights.
    pub fn active(&self) -> impl Iterator<Item = &str> {
        let marked = self.iter().zip(&self.active);
        marked.filter(|x| *x.1).map(|x| x.0)
    }

    /// A copy of the book without `call` (case-insensitive). The DX profile uses it so that the
    /// expedition's callsign gets its own bonus only, not that bonus plus the book's.
    pub fn without(&self, call: &str) -> CallBook {
        let call = call.trim().to_ascii_uppercase();
        let mut book = self.clone();
        if let Ok(i) = book.calls.binary_search(&call) {
            book.calls.remove(i);
            if !book.weights.is_empty() {
                book.weights.remove(i);
                book.active.remove(i);
            }
        }
        book
    }

    /// Whether the callsign is in the book (case-insensitive).
    pub fn contains(&self, call: &str) -> bool {
        self.calls
            .binary_search_by(|c| c.as_str().cmp(&call.to_ascii_uppercase()))
            .is_ok()
    }

    /// Whether some callsign starts with `prefix` (case-insensitive; the empty prefix matches
    /// whenever the book is not empty).
    pub fn has_prefix(&self, prefix: &str) -> bool {
        let p = prefix.to_ascii_uppercase();
        let i = self.calls.partition_point(|c| c.as_str() < p.as_str());
        self.calls.get(i).is_some_and(|c| c.starts_with(&p))
    }

    /// Callsigns matching `pattern`, where `?` stands for exactly one unknown character; at most
    /// `limit` of them, in alphabetical order.
    pub fn matches(&self, pattern: &str, limit: usize) -> Vec<String> {
        let pat: Vec<char> = pattern.to_ascii_uppercase().chars().collect();
        // the characters before the first '?' narrow the search to a sorted range
        let fixed: String = pat.iter().take_while(|&&c| c != '?').collect();
        let start = self.calls.partition_point(|c| c.as_str() < fixed.as_str());
        self.calls[start..]
            .iter()
            .take_while(|c| c.starts_with(&fixed))
            .filter(|c| {
                c.chars().count() == pat.len()
                    && c.chars().zip(&pat).all(|(a, &b)| b == '?' || a == b)
            })
            .take(limit)
            .cloned()
            .collect()
    }

    /// The callsigns in alphabetical order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.calls.iter().map(String::as_str)
    }

    /// Number of callsigns.
    pub fn len(&self) -> usize {
        self.calls.len()
    }

    /// Whether the book is empty.
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }
}

/// The last word of a token sequence (the tokens after the last space) as text; tokens without a
/// text form make the word unmatchable.
pub(crate) fn last_word(tokens: &[u8]) -> Option<String> {
    let start = tokens
        .iter()
        .rposition(|&t| t == SPACE)
        .map_or(0, |i| i + 1);
    let mut w = String::new();
    for &t in &tokens[start..] {
        let s = token_str(t)?;
        if s.starts_with('<') {
            return None; // a prosign is never part of a callsign
        }
        w.push_str(s);
    }
    Some(w)
}

/// Rewards a finished word that is a known callsign. It never punishes unknown words:
/// the dictionary may be incomplete and must not "correct" what was really sent.
pub struct CallScorer {
    /// Known callsigns.
    pub book: CallBook,
    /// Log-score added once for a known callsign (tuned; start 2.0).
    pub bonus: f32,
}

impl CallScorer {
    fn known(&self, prefix: &[u8]) -> bool {
        last_word(prefix).is_some_and(|w| !w.is_empty() && self.book.contains(&w))
    }
}

impl Scorer for CallScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        if next == SPACE && self.known(prefix) {
            self.bonus
        } else {
            0.0
        }
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        if self.known(prefix) {
            self.bonus
        } else {
            0.0
        }
    }
}

/// Sum of several scorers.
pub struct CombinedScorer(pub Vec<Box<dyn Scorer>>);

impl Scorer for CombinedScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        self.0.iter().map(|s| s.extend(prefix, next)).sum()
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        self.0.iter().map(|s| s.finish(prefix)).sum()
    }
}

/// Rewards a finished word that an earlier transmission of the same channel gave (T38.4, stage
/// 4). The words are the memory of the channel; the scorer is built per transmission, so it
/// holds no state of its own.
///
/// The bonus is paid once per word, at its end, as [`CallScorer`] pays. A word that is also in
/// `book` is the callsign scorer's business: it gets only the difference that makes the bigger of
/// the two bonuses count, `max(0, bonus - book_bonus)`, never their sum. `book` is the book the
/// callsign scorer of the same context rewards, with its bonus `book_bonus`; `None` when there is
/// no such scorer.
pub struct MemoryScorer {
    /// The remembered words, sorted and without duplicates.
    words: Vec<String>,
    /// Log-score added once for a remembered word (not in the book).
    bonus: f32,
    /// The callsign book of the callsign scorer, if the context has one.
    book: Option<Arc<CallBook>>,
    /// The bonus the callsign scorer gives a word of `book`.
    book_bonus: f32,
}

impl MemoryScorer {
    /// A scorer for the words of `words` (duplicates are dropped; the caller keeps them shape
    /// checked). See the type for `book` and `book_bonus`.
    pub fn new(
        words: impl IntoIterator<Item = String>,
        bonus: f32,
        book: Option<Arc<CallBook>>,
        book_bonus: f32,
    ) -> Self {
        let mut words: Vec<String> = words.into_iter().collect();
        words.sort();
        words.dedup();
        MemoryScorer {
            words,
            bonus,
            book,
            book_bonus,
        }
    }

    /// The bonus for the last word of `prefix` once it is finished.
    fn word_bonus(&self, prefix: &[u8]) -> f32 {
        let Some(w) = last_word(prefix) else {
            return 0.0;
        };
        if w.is_empty() || self.words.binary_search(&w).is_err() {
            return 0.0;
        }
        match &self.book {
            Some(book) if book.contains(&w) => (self.bonus - self.book_bonus).max(0.0),
            _ => self.bonus,
        }
    }
}

impl Scorer for MemoryScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        if next == SPACE {
            self.word_bonus(prefix)
        } else {
            0.0
        }
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        self.word_bonus(prefix)
    }
}

/// Lines of a callsign book that are looked at for its release line (`# Release 2026.12.04`).
pub const RELEASE_HEADER_LINES: usize = 20;
/// Longest release value kept; a longer one is not a release (the book's header is untrusted input).
pub const MAX_RELEASE_LEN: usize = 32;
/// Bytes read from the start of a book to find the release; the last, possibly cut, line is not read.
const RELEASE_SCAN_BYTES: usize = 4096;

/// The release of a callsign book (`MASTER.SCP`): the value of a comment line `# Release <value>` among its
/// first [`RELEASE_HEADER_LINES`] lines. `None` when there is no such line, when the value is empty, longer than
/// [`MAX_RELEASE_LEN`] or has any character other than ASCII letters, digits, `.` and `-`. A BOM and CRLF are allowed.
pub fn scp_release(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(RELEASE_SCAN_BYTES)];
    // a cut at the scan limit may split a line: only the lines that end inside the scanned bytes are used
    let whole = if bytes.len() > RELEASE_SCAN_BYTES {
        head.iter()
            .rposition(|&b| b == b'\n')
            .map_or(&head[..0], |i| &head[..i])
    } else {
        head
    };
    let text = String::from_utf8_lossy(whole);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.lines()
        .take(RELEASE_HEADER_LINES)
        .find_map(release_of_line)
}

/// The release value of one header line, or `None` when the line is not `# Release <value>`.
fn release_of_line(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix('#')?.trim_start();
    let after = rest.get(7..)?;
    if !rest.get(..7)?.eq_ignore_ascii_case("release") || !after.starts_with([' ', '\t']) {
        return None;
    }
    let value = after.trim();
    let valid = !value.is_empty()
        && value.len() <= MAX_RELEASE_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    valid.then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn book(calls: &[&str]) -> CallBook {
        CallBook::from_calls(calls.iter().map(|s| s.to_string()))
    }

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    #[test]
    fn pattern_with_one_unknown_character() {
        let b = book(&["SP9ABC", "SP9XBC", "SP9AB"]);
        assert_eq!(b.matches("SP9?BC", 10), vec!["SP9ABC", "SP9XBC"]);
        // exactly one character: the shorter call does not match, a longer one neither
        assert_eq!(b.matches("SP9AB?", 10), vec!["SP9ABC"]);
        assert_eq!(b.matches("SP9?B", 10), vec!["SP9AB"]);
        assert!(b.matches("SP9?", 10).is_empty());
        // several wildcards, a leading wildcard, case, limit
        assert_eq!(b.matches("??9ABC", 10), vec!["SP9ABC"]);
        assert_eq!(b.matches("sp9?bc", 10).len(), 2);
        assert_eq!(b.matches("SP9?BC", 1), vec!["SP9ABC"]);
        assert!(b.matches("SP9?BC", 0).is_empty());
        // no wildcard behaves like an exact lookup
        assert_eq!(b.matches("SP9AB", 10), vec!["SP9AB"]);
        assert!(b.matches("", 10).is_empty());
    }

    #[test]
    fn prefix_and_exact_lookups() {
        let b = book(&["SP9ABC", "DL1XYZ"]);
        assert!(b.has_prefix("SP9"));
        assert!(b.has_prefix("sp9a"));
        assert!(b.has_prefix("SP9ABC"));
        assert!(!b.has_prefix("ZZ9"));
        assert!(!b.has_prefix("SP9ABCD"));
        assert!(b.has_prefix(""));
        assert!(!CallBook::default().has_prefix(""));
        assert!(b.contains("SP9ABC") && b.contains("sp9abc"));
        assert!(!b.contains("SP9AB") && !b.contains(""));
        assert_eq!((b.len(), b.is_empty()), (2, false));
    }

    #[test]
    fn from_calls_sorts_and_removes_duplicates() {
        let b = book(&["b", " a ", "B", "", "  "]);
        assert_eq!(b.len(), 2);
        assert!(b.contains("A") && b.contains("B"));
    }

    #[test]
    fn load_ignores_comments_blank_lines_and_white_space() {
        let dir = cw_testkit::temp_dir().join(format!("cw-scp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("MASTER.SCP");
        std::fs::write(
            &f,
            "!!Order,1,1\r\n# header\n\n  sp9abc  \r\nDL1XYZ\n   # indented comment\nw1aw\n",
        )
        .unwrap();
        let b = CallBook::load(&f).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(b.len(), 3);
        assert!(b.contains("SP9ABC") && b.contains("W1AW") && b.contains("DL1XYZ"));
    }

    #[test]
    fn from_bytes_equals_load_with_bom_comments_and_latin1() {
        let dir = cw_testkit::temp_dir().join(format!("cw-scp-bytes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("MASTER.SCP");
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(
            b"!!Order,1,1\r\n# header\n\n  sp9abc  \r\nDL1XYZ\n   # c\nw1aw\n\xE9X1A\n",
        );
        std::fs::write(&f, &raw).unwrap();
        let loaded = CallBook::load(&f).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let mem = CallBook::from_bytes(&raw);
        assert_eq!(mem, loaded);
        assert!(mem.contains("SP9ABC") && mem.contains("W1AW") && mem.contains("DL1XYZ"));
        assert!(CallBook::from_bytes(b"").is_empty());
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_panic() {
        assert!(CallBook::load(Path::new("no/such/MASTER.SCP")).is_err());
    }

    #[test]
    fn scorer_rewards_a_known_call_when_it_ends_and_never_punishes() {
        let sc = CallScorer {
            book: book(&["SP9ABC"]),
            bonus: 2.0,
        };
        assert_eq!(sc.extend(&tok("CQ SP9ABC"), SPACE), 2.0);
        assert_eq!(sc.extend(&tok("CQ SP9ABD"), SPACE), 0.0);
        // only a space ends the word; another character does not
        assert_eq!(sc.extend(&tok("CQ SP9ABC"), tok("X")[0]), 0.0);
        assert_eq!(sc.extend(&[], SPACE), 0.0);
        let mut cq = tok("CQ");
        cq.push(SPACE);
        assert_eq!(sc.extend(&cq, SPACE), 0.0); // an empty last word is not a call
                                                // the word is only the part after the last space
        assert_eq!(sc.extend(&tok("SP9ABC DE"), SPACE), 0.0);
        // finish: the same for the last word
        assert_eq!(sc.finish(&tok("CQ SP9ABC")), 2.0);
        assert_eq!(sc.finish(&tok("CQ SP9ABD")), 0.0);
        // (`encode` drops trailing spaces, so the space token is appended by hand)
        let mut spaced = tok("CQ SP9ABC");
        spaced.push(SPACE);
        assert_eq!(sc.finish(&spaced), 0.0);
        // never negative
        for p in ["", "X", "CQ ", "QQQ QQ9QQQ", "SP9AB"] {
            assert!(sc.extend(&tok(p), SPACE) >= 0.0 && sc.finish(&tok(p)) >= 0.0);
        }
    }

    #[test]
    fn iter_lists_the_callsigns_in_alphabetical_order() {
        let b = book(&["SP9ABC", "DL1XYZ"]);
        assert_eq!(b.iter().collect::<Vec<_>>(), vec!["DL1XYZ", "SP9ABC"]);
    }

    #[test]
    fn a_book_joined_with_a_list_knows_both_and_has_weights() {
        let own = book(&["DL1XYZ", "K1ABC", "W1AW"]);
        let list = b"* 20\n9A1AA 5\nK1ABC 300\nK1ABD 7\nZZ1Z 9\n";
        let b = own.joined(&ActiveCalls::from_bytes(list).unwrap());
        let all: Vec<_> = b.iter().zip(b.weights().unwrap().iter().copied()).collect();
        let want = [
            ("9A1AA", 5),
            ("DL1XYZ", 20),
            ("K1ABC", 300),
            ("K1ABD", 7),
            ("W1AW", 20),
            ("ZZ1Z", 9),
        ];
        assert_eq!(all, want);
        assert!(b.contains("k1abd") && b.contains("W1AW") && !b.contains("K1ABE"));
        assert_eq!(b.matches("K1AB?", 5), ["K1ABC", "K1ABD"]);
        assert!(own.weights().is_none() && !own.contains("K1ABD"));
        // on the air were those of the list alone
        assert!(b.active().eq(["9A1AA", "K1ABC", "K1ABD", "ZZ1Z"]));
        assert_eq!(own.active().count(), 0);
        // a callsign goes with its weight
        let less = b.without("dl1xyz");
        assert_eq!(
            (less.len(), less.weights().unwrap()),
            (5, &[5, 300, 7, 20, 9][..])
        );
        assert!(b.without("K1ABC").active().eq(["9A1AA", "K1ABD", "ZZ1Z"]));
        assert_eq!(own.without("K1ABC"), book(&["DL1XYZ", "W1AW"]));
        assert_eq!(own.without("K9ZZ"), own);
    }

    #[test]
    fn a_prosign_inside_a_word_never_counts_as_a_call() {
        // even if the book (wrongly) holds the text of a prosign
        let sc = CallScorer {
            book: book(&["<SK>", "SP9<SK>"]),
            bonus: 1.0,
        };
        let sk = (0u8..=255).find(|&t| token_str(t) == Some("<SK>")).unwrap();
        assert_eq!(sc.extend(&[sk], SPACE), 0.0);
        let mut mixed = tok("SP9");
        mixed.push(sk);
        assert_eq!(sc.extend(&mixed, SPACE), 0.0);
        assert_eq!(sc.finish(&mixed), 0.0);
    }

    #[test]
    fn a_bom_and_non_utf8_bytes_do_not_corrupt_the_book() {
        let dir = cw_testkit::temp_dir().join(format!("cw-scp-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("MASTER.SCP");
        std::fs::write(&f, b"\xEF\xBB\xBFSP9ABC\nDL1XYZ\n").unwrap();
        let b = CallBook::load(&f).unwrap();
        assert!(b.contains("SP9ABC") && b.contains("DL1XYZ") && b.len() == 2);
        // a BOM in front of a comment line keeps it a comment
        std::fs::write(&f, b"\xEF\xBB\xBF# header\nSP9ABC\n").unwrap();
        assert_eq!(CallBook::load(&f).unwrap().len(), 1);
        // a Latin-1 byte inside a comment does not reject the file
        std::fs::write(&f, b"# Pozna\xF1\nSP9ABC\n").unwrap();
        let b = CallBook::load(&f).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(b.contains("SP9ABC"));
    }

    struct Fixed(f32, f32);

    impl Scorer for Fixed {
        fn extend(&self, _: &[u8], _: u8) -> f32 {
            self.0
        }

        fn finish(&self, _: &[u8]) -> f32 {
            self.1
        }
    }

    #[test]
    fn combined_scorer_sums_its_parts() {
        let c = CombinedScorer(vec![Box::new(Fixed(1.0, 0.5)), Box::new(Fixed(-0.25, 2.0))]);
        assert!((c.extend(&[1], 2) - 0.75).abs() < 1e-9);
        assert!((c.finish(&[1]) - 2.5).abs() < 1e-9);
        assert_eq!(CombinedScorer(vec![]).extend(&[], 1), 0.0);
    }

    #[test]
    fn the_scorer_changes_the_beam_result() {
        use crate::beam::beam_search;
        use cw_core::consts::VOCAB;
        // two equally likely 1-token readings: A (token of 'A') and B; a book that knows only "B"
        let (a, b) = (tok("A")[0], tok("B")[0]);
        let mut row = vec![f32::NEG_INFINITY; VOCAB];
        row[0] = 0.01f32.ln();
        row[a as usize] = 0.5f32.ln();
        row[b as usize] = 0.49f32.ln();
        let lp: Vec<f32> = row.clone();
        let plain = beam_search(&lp, 5, 1, &crate::beam::NullScorer);
        assert_eq!(plain[0].tokens, vec![a]);
        let sc = CallScorer {
            book: book(&["B"]),
            bonus: 2.0,
        };
        let with = beam_search(&lp, 5, 1, &sc);
        assert_eq!(with[0].tokens, vec![b]);
        assert!((with[0].log_ctx - 2.0).abs() < 1e-6);
    }

    #[test]
    fn memory_pays_a_remembered_word_once_at_its_end() {
        let mem = MemoryScorer::new(["DL1XYZ".to_string()], 2.0, None, 0.0);
        let p = tok("CQ DL1XYZ");
        assert_eq!(mem.extend(&p, SPACE), 2.0);
        assert_eq!(mem.finish(&p), 2.0);
        // not at the end of the word, not for a word that is not remembered, not after the space
        assert_eq!(mem.extend(&tok("CQ DL1XY"), tok("Z")[0]), 0.0);
        assert_eq!(mem.finish(&tok("CQ DL1XY")), 0.0);
        assert_eq!(mem.extend(&tok("CQ DL1XYZ"), tok("A")[0]), 0.0);
        assert_eq!(mem.extend(&tok("CQ SP9ABC"), SPACE), 0.0);
        // the empty word after a space the search has already put in the prefix
        let mut after_space = tok("CQ DL1XYZ");
        after_space.push(SPACE);
        assert_eq!(mem.extend(&after_space, SPACE), 0.0);
    }

    #[test]
    fn memory_never_adds_to_the_book_bonus_it_takes_the_bigger_one() {
        let b = Arc::new(book(&["SP9ABC"]));
        let call = CallScorer {
            book: (*b).clone(),
            bonus: 0.5,
        };
        let mem = MemoryScorer::new(["SP9ABC".to_string()], 2.0, Some(b.clone()), 0.5);
        let both = CombinedScorer(vec![Box::new(call), Box::new(mem)]);
        let p = tok("SP9ABC");
        // the callsign scorer's 0.5 and the memory's 1.5 make 2.0, the bigger of the two bonuses
        assert_eq!(both.extend(&p, SPACE), 2.0);
        assert_eq!(both.finish(&p), 2.0);
        // a book bonus bigger than the memory's: the memory adds nothing
        let big = MemoryScorer::new(["SP9ABC".to_string()], 1.0, Some(b.clone()), 2.0);
        assert_eq!(big.finish(&p), 0.0);
        // a word that is not in the book gets the whole memory bonus
        let other = MemoryScorer::new(["DL1XYZ".to_string()], 2.0, Some(b), 0.5);
        assert_eq!(other.finish(&tok("DL1XYZ")), 2.0);
    }

    #[test]
    fn the_release_is_read_from_the_header_line_of_the_real_format() {
        let head = "!!Order,1,1\r\n#\r\n# Super Check Partial\r\n# Release 2026.11.13\r\n# Generated by bb-scp\r\nSP9ABC\r\n";
        assert_eq!(scp_release(head.as_bytes()).as_deref(), Some("2026.11.13"));
        // a BOM before the first line and plain line feeds are the same
        let bom = "\u{feff}# Release 2026.12.04\nSP9ABC\n";
        assert_eq!(scp_release(bom.as_bytes()).as_deref(), Some("2026.12.04"));
        // the keyword is not case sensitive; the value is trimmed
        assert_eq!(
            scp_release(b"#  RELEASE\t1.2-b  \n").as_deref(),
            Some("1.2-b")
        );
    }

    #[test]
    fn a_book_without_a_release_line_has_no_release() {
        let fixture =
            "!!Order,1,1\r\n#\r\n# Fixture for tests: invented callsigns only\r\nSP1QXA\r\n";
        assert_eq!(scp_release(fixture.as_bytes()), None);
        assert_eq!(scp_release(b""), None);
        assert_eq!(scp_release(b"SP9ABC\nDL1XYZ\n"), None);
    }

    #[test]
    fn garbage_is_not_a_release() {
        for bad in [
            "Release 2026.12.04\n",
            "# Release\n",
            "# Release \n",
            "# Releases 2026.12.04\n",
            "# Release 2026.12.04 extra\n",
            "# Release <script>\n",
            "# Release 2026/12/04\n",
            "# Release 2026_12_04\n",
            "# Release \u{ff12}\u{ff10}\u{ff12}\u{ff16}\n",
            "# Release 2026.12.04\u{0}\n",
        ] {
            assert_eq!(scp_release(bad.as_bytes()), None, "{bad:?}");
        }
        // bytes that are not UTF-8 do not give a release by accident
        assert_eq!(scp_release(b"# Release 2026.\xff\n"), None);
    }

    #[test]
    fn a_release_of_the_longest_allowed_length_is_kept_and_a_longer_one_is_not() {
        let max = "9".repeat(MAX_RELEASE_LEN);
        assert_eq!(
            scp_release(format!("# Release {max}\n").as_bytes()),
            Some(max.clone())
        );
        let long = "9".repeat(MAX_RELEASE_LEN + 1);
        assert_eq!(scp_release(format!("# Release {long}\n").as_bytes()), None);
    }

    #[test]
    fn only_the_first_header_lines_are_read() {
        let mut late = "# comment\n".repeat(RELEASE_HEADER_LINES);
        late.push_str("# Release 2026.12.04\n");
        assert_eq!(scp_release(late.as_bytes()), None);
        let mut early = "# comment\n".repeat(RELEASE_HEADER_LINES - 1);
        early.push_str("# Release 2026.12.04\n");
        assert_eq!(scp_release(early.as_bytes()).as_deref(), Some("2026.12.04"));
    }

    #[test]
    fn a_release_line_cut_by_the_scan_limit_is_not_read_in_part() {
        // the line starts at byte 4081; the scan stops at 4096, inside the value "2026.12.04"
        let mut cut = " ".repeat(4080);
        cut.push_str("\n# Release 2026.12.04");
        assert_eq!(scp_release(cut.as_bytes()), None);
        // the same line, whole, inside the scanned bytes is read
        let mut whole = " ".repeat(4000);
        whole.push_str("\n# Release 2026.12.04\n");
        assert_eq!(scp_release(whole.as_bytes()).as_deref(), Some("2026.12.04"));
    }

    #[test]
    fn a_book_expects_the_callsigns_that_have_a_weight() {
        let book = CallBook::from_calls(["K1ABC", "DL1XYZ"].map(String::from));
        // without weights: the book itself
        assert!(matches!(book.expected(), Cow::Borrowed(b) if b.len() == 2));
        let list = ActiveCalls::from_bytes(b"* 0\nK1ABC 3\nSP9ABC 5\n").unwrap();
        let joined = book.joined(&list);
        assert!(joined.contains("DL1XYZ") && joined.len() == 3);
        let expected = joined.expected();
        assert_eq!(expected.iter().collect::<Vec<_>>(), ["K1ABC", "SP9ABC"]);
        assert_eq!(expected.weights(), Some(&[3, 5][..]));
        assert_eq!(expected.active().collect::<Vec<_>>(), ["K1ABC", "SP9ABC"]);
        // with a weight for the others nothing is left out, and nothing is copied
        let list = ActiveCalls::from_bytes(b"* 20\nK1ABC 3\n").unwrap();
        let joined = book.joined(&list);
        assert!(matches!(joined.expected(), Cow::Borrowed(b) if b.len() == 2));
    }
}
