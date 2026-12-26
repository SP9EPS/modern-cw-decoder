//! The labels of the stations on the waterfall (M66, T66.4): the two levels of the setting `wf_labels` (plus "off"), the text of a label and the
//! floors that keep close labels from covering each other. Shared by the program and the page (`web/wflabel.js` is the twin); pure, no drawing.

/// How much a label says (the setting `wf_labels`; D9 of M66).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelLevel {
    /// No labels (the lines stay).
    Off,
    /// The mark of the queue and the callsign (the pitch while there is no callsign).
    Call,
    /// ... and the seconds left of the window to call.
    Full,
}

impl LabelLevel {
    /// The stored word of the level.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Call => "call",
            Self::Full => "full",
        }
    }

    /// The level of a stored word, `None` for anything else (an empty word means "not chosen yet"). The old word `points` ("callsign + points",
    /// before the points left the screen, T66.12b) is read as the callsign.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "call" | "points" => Some(Self::Call),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    /// The level in force: the stored one, else the migration of the old yes/no setting: "yes" is the callsign, "no" is off (D9; "callsign +
    /// points" of the Contest area is gone since the points are not shown, T66.12b).
    pub fn resolve(stored: &str, legacy_on: bool) -> Self {
        Self::parse(stored).unwrap_or(if legacy_on { Self::Call } else { Self::Off })
    }
}

/// The text of a label: the mark of the queue (`[1]`), the callsign or the pitch, then, at the full level, the seconds left of the window. The points
/// of the queue are not shown anywhere: they only order the queue.
pub fn label_text(level: LabelLevel, tag: Option<&str>, who: &str, left_s: Option<u32>) -> String {
    let mut s = String::new();
    if let Some(t) = tag {
        s.push_str(&format!("[{t}] "));
    }
    s.push_str(who);
    if level == LabelLevel::Full {
        if let Some(l) = left_s {
            s.push_str(&format!(" {l}s"));
        }
    }
    s
}

/// The callsign of a label: that of the Radar's row (with a `?` while it is not confirmed), and without one that of the card. A step of the tuning
/// opens another channel, whose row of the Radar begins anew: a callsign the card is sure of is not doubted again for that.
pub fn label_call<'a>(radar: Option<&'a str>, card: Option<&'a str>) -> Option<&'a str> {
    let doubted = radar.and_then(|r| r.strip_suffix('?'));
    if doubted.is_some() && doubted == card {
        card
    } else {
        radar.or(card)
    }
}

/// A horizontal span `[left, right]` of a label.
pub type Span = (f32, f32);

/// The most floors of labels along the frequency axis of the vertical picture.
pub const MAX_FLOORS: usize = 3;

/// What one label gets: its text (full or short) on a floor, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The short form was used.
    pub short: bool,
    /// The floor, 0 is the one at the axis.
    pub floor: usize,
}

/// Places the labels (in the given order, the better stations first): a label takes its full text on the lowest floor where it stays `gap` clear of the
/// labels already there, else its short form on such a floor, else it is left out (`None`). Items are `(full, short)` horizontal spans `[left, right]`;
/// `taken` are the spans of floor 0 that belong to something else (the triangles of the listening places at the axis, FUNC6.4).
pub fn place_floors(
    items: &[(Span, Option<Span>)],
    taken: &[Span],
    gap: f32,
    floors: usize,
) -> Vec<Option<Placed>> {
    let mut placed: Vec<Vec<Span>> = vec![Vec::new(); floors.max(1)];
    placed[0].extend(taken);
    let clear = |a: Span, f: &[Span]| f.iter().all(|p| a.0 >= p.1 + gap || p.0 >= a.1 + gap);
    items
        .iter()
        .map(|&(full, short)| {
            for (short_form, span) in [(false, Some(full)), (true, short)] {
                let Some(span) = span else { continue };
                if let Some(f) = placed.iter().position(|f| clear(span, f)) {
                    placed[f].push(span);
                    return Some(Placed {
                        short: short_form,
                        floor: f,
                    });
                }
            }
            None
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_levels_round_trip_and_an_empty_word_is_not_chosen() {
        for l in [LabelLevel::Off, LabelLevel::Call, LabelLevel::Full] {
            assert_eq!(LabelLevel::parse(l.as_str()), Some(l));
        }
        assert_eq!(LabelLevel::parse(""), None);
        assert_eq!(LabelLevel::parse("loud"), None);
    }

    #[test]
    fn t6612b_the_old_word_points_is_the_callsign() {
        // T66.12b: "callsign + points" is gone; a stored choice of it shows the callsign
        assert_eq!(LabelLevel::parse("points"), Some(LabelLevel::Call));
        assert_eq!(LabelLevel::resolve("points", false), LabelLevel::Call);
    }

    #[test]
    fn the_old_yes_no_setting_migrates() {
        // T66.12b: "yes" was "callsign + points" in Contest; with no points on the screen it is the callsign in every area
        assert_eq!(LabelLevel::resolve("", true), LabelLevel::Call);
        assert_eq!(LabelLevel::resolve("", false), LabelLevel::Off);
        assert_eq!(LabelLevel::resolve("full", false), LabelLevel::Full);
        assert_eq!(LabelLevel::resolve("junk", true), LabelLevel::Call);
    }

    #[test]
    fn a_label_says_more_with_each_level() {
        let t = |l| label_text(l, Some("1"), "DL1ABC", Some(6));
        assert_eq!(t(LabelLevel::Call), "[1] DL1ABC");
        assert_eq!(t(LabelLevel::Full), "[1] DL1ABC 6s");
        assert_eq!(label_text(LabelLevel::Full, None, "612 Hz", None), "612 Hz");
    }

    #[test]
    fn the_callsign_of_a_label_is_the_radars_but_a_sure_one_of_the_card_is_not_doubted() {
        for (radar, card, want) in [
            (Some("DL1ABC"), Some("CQ DL1ABC"), Some("DL1ABC")),
            (Some("DL1ABC?"), None, Some("DL1ABC?")),
            (Some("DL1ABC?"), Some("DL1ABC?"), Some("DL1ABC?")),
            (Some("DL1ABC?"), Some("DL1ABC"), Some("DL1ABC")),
            (Some("DL1ABC?"), Some("S52AB"), Some("DL1ABC?")),
            (None, Some("CQ DL1ABC"), Some("CQ DL1ABC")),
            (None, None, None),
        ] {
            assert_eq!(label_call(radar, card), want, "{radar:?} {card:?}");
        }
    }

    #[test]
    fn close_labels_go_to_other_floors_then_short_then_out() {
        // four labels on top of each other: three floors, the fourth is out; its short form fits nowhere either
        let full = (100.0, 160.0);
        let items = vec![(full, Some((100.0, 130.0))); 4];
        let p = place_floors(&items, &[], 4.0, 3);
        assert_eq!(
            p[0],
            Some(Placed {
                short: false,
                floor: 0
            })
        );
        assert_eq!(
            p[1],
            Some(Placed {
                short: false,
                floor: 1
            })
        );
        assert_eq!(
            p[2],
            Some(Placed {
                short: false,
                floor: 2
            })
        );
        assert_eq!(p[3], None);
        // apart they all stay on the first floor
        let apart = [((0.0, 50.0), None), ((60.0, 110.0), None)];
        assert!(place_floors(&apart, &[], 4.0, 3)
            .iter()
            .all(|x| x.map(|p| p.floor) == Some(0)));
        // the short form is used when the full text fits nowhere but the short one does
        let items = vec![
            ((0.0, 100.0), None),
            ((0.0, 100.0), None),
            ((0.0, 100.0), None),
            ((90.0, 190.0), Some((120.0, 150.0))),
        ];
        let p = place_floors(&items, &[], 4.0, 3);
        assert_eq!(
            p[3],
            Some(Placed {
                short: true,
                floor: 0
            })
        );
    }

    #[test]
    fn what_stands_at_the_axis_lifts_the_labels_it_would_touch() {
        // a triangle at the axis from 96 to 108: the label over it, and the one closer to it than the gap, stand a floor up; the one clear of it stays
        let on = |l, r| ((l, r), None);
        let floors = |items: &[(Span, Option<Span>)], taken: &[Span], floors| {
            let placed = place_floors(items, taken, 4.0, floors);
            let floor = |p: Option<Placed>| p.map(|p| p.floor);
            placed.into_iter().map(floor).collect::<Vec<_>>()
        };
        let triangle = [(96.0, 108.0)];
        assert_eq!(floors(&[on(100.0, 160.0)], &triangle, 3), [Some(1)]);
        assert_eq!(floors(&[on(111.0, 160.0)], &triangle, 3), [Some(1)]);
        assert_eq!(floors(&[on(112.0, 160.0)], &triangle, 3), [Some(0)]);
        // it takes the axis alone: two labels over it stand on the two floors above, the third nowhere
        let same = [on(90.0, 150.0); 3];
        assert_eq!(floors(&same, &triangle, 3), [Some(1), Some(2), None]);
        // a picture with one floor has no other place for them
        assert_eq!(floors(&same, &triangle, 1), [None; 3]);
    }
}
