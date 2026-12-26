//! The tree of Morse codes.

use cw_core::consts::VOCAB;
use cw_core::morse;
use cw_core::token;

/// The token of the sign of an error.
pub(super) const ERR: u8 = (VOCAB - 1) as u8;
/// The sign of an error is a row of eight dots; up to this many are read as one.
const MOST_DOTS: usize = 12;

/// The tree of all codes: node 0 is the start of a character, a step is a dot or a dash. Nodes with a step onwards have the
/// numbers `0..inner`; there are at most 64 nodes, so that a set of them is a number.
pub(super) struct Code {
    /// The node after a dot and after a dash (0 = no code goes on this way).
    pub child: Vec<[u8; 2]>,
    /// The token whose code ends at a node (0 = none).
    pub token: Vec<u8>,
    /// The node before, and whether the step from it is a dash.
    pub parent: Vec<(u8, bool)>,
    /// Number of nodes with a step onwards.
    pub inner: usize,
}

impl Code {
    pub fn new() -> Code {
        let mut nodes: Vec<([usize; 2], u8, (usize, bool))> = vec![([0; 2], 0, (0, false))];
        let mut add = |token: u8, code: &str| {
            let mut n = 0;
            for c in code.chars() {
                let dash = c == '-';
                if nodes[n].0[usize::from(dash)] == 0 {
                    nodes.push(([0; 2], 0, (n, dash)));
                    nodes[n].0[usize::from(dash)] = nodes.len() - 1;
                }
                n = nodes[n].0[usize::from(dash)];
            }
            nodes[n].1 = token;
        };
        for t in 0..VOCAB as u8 {
            if let Some(code) = morse::pattern(t) {
                add(t, code);
            }
        }
        let shortest = morse::pattern(ERR).map_or(8, str::len);
        for n in shortest + 1..=MOST_DOTS {
            add(ERR, &".".repeat(n));
        }

        // the nodes with a step onwards first
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order.sort_by_key(|&k| (nodes[k].0 == [0; 2], k));
        let mut number = vec![0u8; nodes.len()];
        for (i, &k) in order.iter().enumerate() {
            number[k] = i as u8;
        }
        Code {
            child: order
                .iter()
                .map(|&k| nodes[k].0.map(|c| number[c]))
                .collect(),
            token: order.iter().map(|&k| nodes[k].1).collect(),
            parent: order
                .iter()
                .map(|&k| (number[nodes[k].2 .0], nodes[k].2 .1))
                .collect(),
            inner: nodes.iter().filter(|n| n.0 != [0; 2]).count(),
        }
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.token.len()
    }
}

/// Number of marks of a token.
pub(super) fn marks(t: u8) -> usize {
    morse::pattern(t).map_or(0, str::len)
}

/// Length of a token in dots.
pub(super) fn dots(t: u8) -> f64 {
    let code = morse::pattern(t).unwrap_or("");
    let marks = code.chars().map(|c| if c == '-' { 4.0 } else { 2.0 });
    (marks.sum::<f64>() - 1.0).max(0.0)
}

/// Whether the code of a token has a dash.
pub(super) fn has_dash(t: u8) -> bool {
    morse::pattern(t).is_some_and(|p| p.contains('-'))
}

/// The tokens of a word; `None` when a sign has no code.
pub(super) fn tokens(word: &str) -> Option<Vec<u8>> {
    token::encode(word)
        .ok()
        .filter(|w| !w.is_empty() && !w.contains(&token::SPACE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The node at the end of a code.
    fn walk(c: &Code, code: &str) -> usize {
        code.chars()
            .fold(0, |n, s| usize::from(c.child[n][usize::from(s == '-')]))
    }

    #[test]
    fn every_code_leads_to_its_token() {
        let c = Code::new();
        for t in 2..VOCAB as u8 {
            assert_eq!(c.token[walk(&c, morse::pattern(t).unwrap())], t);
        }
        for n in 8..=12 {
            assert_eq!(c.token[walk(&c, &".".repeat(n))], ERR);
        }
        assert_eq!(c.token[walk(&c, "......")], 0);
    }

    #[test]
    fn the_nodes_with_a_step_onwards_come_first() {
        let c = Code::new();
        assert!(c.len() <= 64);
        assert_eq!(c.token[0], 0);
        for n in 0..c.len() {
            assert_eq!(c.child[n] != [0; 2], n < c.inner, "{n}");
            for (dash, &k) in c.child[n].iter().enumerate().filter(|x| *x.1 != 0) {
                assert_eq!(c.parent[usize::from(k)], (n as u8, dash == 1));
            }
        }
    }

    #[test]
    fn words_become_tokens() {
        assert_eq!(tokens("SP5/P"), token::encode("SP5/P").ok());
        assert_eq!(tokens("<ERR>"), Some(vec![ERR]));
        assert!(tokens("A#").is_none() && tokens("").is_none());
        assert!(has_dash(2) && !has_dash(6) && marks(6) == 1 && marks(1) == 0);
    }
}
