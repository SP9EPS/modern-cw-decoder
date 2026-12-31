//! Keyboard shortcuts of the main window (T15.4): the table is the one source of the mapping and
//! of the list shown to the operator. No unmodified function key is used: F1 and F5 belong to the
//! contest logger (N1MM: CQ and the other callsign), and the page lives in a browser.

use crate::strings::{fill, s as txt, Strings};
use cw_lang::sap::ActionKind;
use egui::{Key, Modifiers};

/// What a shortcut asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// `Ctrl+Shift+Enter`: start or stop.
    StartStop,
    /// `Ctrl+Enter`: the radio is tuned to the next station of the queue of the Contest area (FUNC2.7, the key chosen on
    /// 2026-12-23). With [`Action::StartStop`] on the same key, `Shift` tells them apart.
    TuneNext,
    /// `Ctrl+Backspace`: clear the text (a notice offers "Undo" for 10 s). Not `Ctrl+L`: browsers keep it.
    ClearText,
    /// `Ctrl+,`: open the settings window.
    OpenSettings,
    /// `Ctrl+F1`: the About window.
    About,
    /// `Ctrl+.`: the bar window, or back to the full window (not `Ctrl+K`: N1MM and the browsers use it).
    ToggleCompact,
    /// `Ctrl+T`: the full window stays on top, or not.
    ToggleOnTop,
    /// `Ctrl+1` .. `Ctrl+4` (also `Alt+`): Ragchew, Contest, DX, Learn.
    Workspace(crate::workspace::Workspace),
    /// `Ctrl+B`: mark the last 15 seconds as decoded wrongly.
    MarkBad,
    /// `Ctrl+Shift+B`: the same, with the real text typed in a small window.
    MarkBadWithText,
    /// `Ctrl+Shift+C`: the newest callsign goes to the clipboard (T39.45).
    CopyNewestCall,
    /// `X`: the run station and the caller of the exchange on the card trade places, for the exchange that is on the card (T38.19).
    SwapRoles,
    /// `Ctrl+M`: one signal or every signal (from RTTY: one signal).
    ToggleMode,
    /// `Ctrl+Y`: CW or RTTY.
    ToggleRtty,
    /// `End`: the text view jumps to its end (the "new" button does the same).
    ToEnd,
    /// `Left`/`Right` (one tuning step) and `Shift` with them (five steps): the number of steps,
    /// negative for down. The step is a setting (10 Hz by default).
    FreqSteps(f64),
    /// `PgUp`/`PgDn` (and `Shift` with them): the dial of the SDR by 1 kHz (10 kHz with `Shift`), the value in kHz, negative for down;
    /// it acts only while an SDR is received (M44, T44.14).
    SdrDial(f64),
    /// `[` and `]`: the reveal delay of the Learn area, one step less or more (M49, T49.3); the number of steps. R (not Space, which
    /// presses the button that has the focus) is [`Action::LearnShowAll`].
    LearnLag(i32),
    /// `R`: the Learn area reveals all text now (M49, T49.3).
    LearnShowAll,
    /// `,`: the Learn area plays the last seconds again (the length of the last replay button used; T49.4).
    LearnReplay,
    /// `W`: the Learn area plays again from the last word (T49.4).
    LearnWord,
    /// `P`: the Learn area pauses the sound, or goes on (T49.4).
    LearnPause,
    /// `L`: the Learn area is back at the live sound (T49.4).
    LearnLive,
    /// `Ctrl+R`: the radio goes back to where it stood before `Ctrl+Enter` (FUNC2.13).
    TuneBack,
    /// `N`, `F`, `K`, `H`, `B` (no modifier): the queue "Next Best Station" of the Contest area (M50, T50.4): the next proposal, pin or unpin,
    /// skip until the next CQ, listen (the tone of the program, never the radio) and back.
    Sap(cw_lang::sap::ActionKind),
    /// `O`: the Learn area loops the last fragment, or ends the loop (T49.11); `Esc` ends it too.
    LearnLoop,
    /// `1` to `4` (no modifier): answer 1 to 4 of the quiz of the Learn area while a question is open (T49.12); the number is the index (0 to 3).
    LearnQuiz(usize),
    /// `S`: the replay of the Learn area goes to the next slower speed, and from the slowest back to full speed (T49.5).
    LearnSpeed,
    /// `+` and `-`: the speed of the horizontal waterfall, one column a second more or less (T38.16); the number of steps.
    WfSpeed(i32),
    /// `Ctrl` with `Up`/`Down`: the waterfall is zoomed in (1) or out (-1) about the station that is heard (FUNC8).
    WfZoom(i32),
    /// `Ctrl` with `Left`/`Right`: the view of the waterfall moves down (-1) or up (1) the band.
    WfMove(i32),
    /// `T`: the waterfall stops where it is, or goes live again (FUNC8.5).
    WfPause,
    /// `Shift` with `Up`/`Down`: the waterfall one step earlier (1; a live one stops) or later (-1) (FUNC8.5).
    WfStep(i32),
    /// `Ctrl+Home`: the waterfall is back at the span of the setting.
    WfBack,
    /// `Z`: "Magic selection" (M50, T50.7) opens with the last 6 s round the tuning, or closes. While it is open the arrows move the
    /// rectangle (`Shift` resizes it), `Enter` confirms, `Space` plays, `S` is the speed and `Esc` closes.
    Magnify,
    /// `V`: the window of "Replay of the DX" with the newest film (FUNC5.5).
    Replay,
    /// `Q`: the panel "A place for CQ", or away with it (FUNC4.3). While it is open the arrows choose, `Enter` tunes the radio and `Esc` closes.
    CqPlace,
    /// `Space` (no modifier): the audio file that plays pauses, or goes on (T57.1, D3). It does nothing while a control has the keyboard
    /// focus (a button takes Space itself), for an IQ file (its own Space plays the decoded text) or when no file plays.
    FilePause,
}

/// One line of the shortcut list: the key that is pressed, what it does and the text shown.
pub struct Entry {
    /// The key to press (the keys of a group such as `Ctrl+1/2/3` give the first one).
    #[allow(dead_code)] // read by the test that keeps this table and `action_for` equal
    pub press: (Key, Modifiers),
    /// What it does; `None` for a shortcut handled outside [`action_for`] (the text size).
    pub action: Option<Action>,
    /// The line of the list in the language of the window; `{}` is the tuning step in Hz.
    pub text: fn(&Strings) -> &'static str,
    /// What the line starts with (empty where the key names are words of the language).
    #[allow(dead_code)] // read by the same test
    pub keys: &'static str,
}

const CMD: Modifiers = Modifiers::COMMAND;
const NONE: Modifiers = Modifiers::NONE;

/// The shortcuts, in the order of the list. The page has the same table in `web/app.js`.
pub const ENTRIES: [Entry; 45] = [
    Entry {
        press: (Key::Enter, Modifiers { shift: true, ..CMD }),
        action: Some(Action::StartStop),
        text: |s| s.sc_start_stop,
        keys: "Ctrl+Shift+Enter",
    },
    Entry {
        press: (Key::F1, CMD),
        action: Some(Action::About),
        text: |s| s.sc_about,
        keys: "Ctrl+F1",
    },
    Entry {
        press: (Key::Backspace, CMD),
        action: Some(Action::ClearText),
        text: |s| s.sc_clear,
        keys: "Ctrl+Backspace",
    },
    Entry {
        press: (Key::Comma, CMD),
        action: Some(Action::OpenSettings),
        text: |s| s.sc_settings,
        keys: "Ctrl+,",
    },
    Entry {
        press: (Key::Num1, CMD),
        action: Some(Action::Workspace(crate::workspace::Workspace::Ragchew)),
        text: |s| s.sc_area,
        keys: "Ctrl+1/2/3/4",
    },
    Entry {
        press: (Key::Period, CMD),
        action: Some(Action::ToggleCompact),
        text: |s| s.sc_bar,
        keys: "Ctrl+.",
    },
    Entry {
        press: (Key::M, CMD),
        action: Some(Action::ToggleMode),
        text: |s| s.sc_mode,
        keys: "Ctrl+M",
    },
    Entry {
        press: (Key::Y, CMD),
        action: Some(Action::ToggleRtty),
        text: |s| s.sc_rtty,
        keys: "Ctrl+Y",
    },
    Entry {
        press: (Key::T, CMD),
        action: Some(Action::ToggleOnTop),
        text: |s| s.sc_on_top,
        keys: "Ctrl+T",
    },
    Entry {
        press: (Key::B, CMD),
        action: Some(Action::MarkBad),
        text: |s| s.sc_mark,
        keys: "Ctrl+B",
    },
    Entry {
        press: (Key::B, Modifiers { shift: true, ..CMD }),
        action: Some(Action::MarkBadWithText),
        text: |s| s.sc_mark_text,
        keys: "Ctrl+Shift+B",
    },
    Entry {
        press: (Key::C, Modifiers { shift: true, ..CMD }),
        action: Some(Action::CopyNewestCall),
        text: |s| s.sc_copy_call,
        keys: "Ctrl+Shift+C",
    },
    Entry {
        press: (Key::X, NONE),
        action: Some(Action::SwapRoles),
        text: |s| s.sc_swap,
        keys: "X",
    },
    Entry {
        press: (Key::ArrowRight, NONE),
        action: Some(Action::FreqSteps(1.0)),
        text: |s| s.sc_tune,
        keys: "",
    },
    Entry {
        press: (Key::ArrowRight, Modifiers::SHIFT),
        action: Some(Action::FreqSteps(5.0)),
        text: |s| s.sc_tune_big,
        keys: "",
    },
    Entry {
        press: (Key::PageUp, NONE),
        action: Some(Action::SdrDial(1.0)),
        text: |s| s.sc_sdr_dial,
        keys: "",
    },
    Entry {
        press: (Key::End, NONE),
        action: Some(Action::ToEnd),
        text: |s| s.sc_end,
        keys: "End",
    },
    Entry {
        press: (Key::Num0, CMD),
        action: None,
        text: |s| s.sc_text_size,
        keys: "Ctrl +/-/0",
    },
    Entry {
        press: (Key::CloseBracket, NONE),
        action: Some(Action::LearnLag(1)),
        text: |s| s.sc_learn_lag,
        keys: "[ / ]",
    },
    Entry {
        press: (Key::R, NONE),
        action: Some(Action::LearnShowAll),
        text: |s| s.sc_learn_show,
        keys: "R",
    },
    Entry {
        press: (Key::Comma, NONE),
        action: Some(Action::LearnReplay),
        text: |s| s.sc_learn_replay,
        keys: ",",
    },
    Entry {
        press: (Key::W, NONE),
        action: Some(Action::LearnWord),
        text: |s| s.sc_learn_word,
        keys: "W",
    },
    Entry {
        press: (Key::P, NONE),
        action: Some(Action::LearnPause),
        text: |s| s.sc_learn_pause,
        keys: "P",
    },
    Entry {
        press: (Key::L, NONE),
        action: Some(Action::LearnLive),
        text: |s| s.sc_learn_live,
        keys: "L",
    },
    Entry {
        press: (Key::O, NONE),
        action: Some(Action::LearnLoop),
        text: |s| s.sc_learn_loop,
        keys: "O",
    },
    Entry {
        press: (Key::Num1, NONE),
        action: Some(Action::LearnQuiz(0)),
        text: |s| s.sc_learn_quiz,
        keys: "1-4",
    },
    Entry {
        press: (Key::S, NONE),
        action: Some(Action::LearnSpeed),
        text: |s| s.sc_learn_speed,
        keys: "S",
    },
    Entry {
        press: (Key::N, NONE),
        action: Some(Action::Sap(ActionKind::Next)),
        text: |s| s.sc_sap_next,
        keys: "N",
    },
    Entry {
        press: (Key::F, NONE),
        action: Some(Action::Sap(ActionKind::TogglePin)),
        text: |s| s.sc_sap_pin,
        keys: "F",
    },
    Entry {
        press: (Key::K, NONE),
        action: Some(Action::Sap(ActionKind::Skip)),
        text: |s| s.sc_sap_skip,
        keys: "K",
    },
    Entry {
        press: (Key::H, NONE),
        action: Some(Action::Sap(ActionKind::Listen)),
        text: |s| s.sc_sap_listen,
        keys: "H",
    },
    Entry {
        press: (Key::B, NONE),
        action: Some(Action::Sap(ActionKind::Back)),
        text: |s| s.sc_sap_back,
        keys: "B",
    },
    Entry {
        press: (Key::Enter, CMD),
        action: Some(Action::TuneNext),
        text: |s| s.sc_tune_next,
        keys: "Ctrl+Enter",
    },
    Entry {
        press: (Key::R, CMD),
        action: Some(Action::TuneBack),
        text: |s| s.sc_tune_back,
        keys: "Ctrl+R",
    },
    Entry {
        press: (Key::Plus, NONE),
        action: Some(Action::WfSpeed(1)),
        text: |s| s.sc_wf_speed,
        keys: "+ / −",
    },
    Entry {
        press: (Key::ArrowUp, CMD),
        action: Some(Action::WfZoom(1)),
        text: |s| s.sc_wf_zoom,
        keys: "Ctrl+↑/↓",
    },
    Entry {
        press: (Key::ArrowRight, CMD),
        action: Some(Action::WfMove(1)),
        text: |s| s.sc_wf_move,
        keys: "Ctrl+←/→",
    },
    Entry {
        press: (Key::T, Modifiers::NONE),
        action: Some(Action::WfPause),
        text: |s| s.sc_wf_stop,
        keys: "T",
    },
    Entry {
        press: (Key::ArrowUp, Modifiers::SHIFT),
        action: Some(Action::WfStep(1)),
        text: |s| s.sc_wf_step,
        keys: "Shift+↑/↓",
    },
    Entry {
        press: (Key::Home, CMD),
        action: Some(Action::WfBack),
        text: |s| s.sc_wf_back,
        keys: "Ctrl+Home",
    },
    Entry {
        press: (Key::Z, NONE),
        action: Some(Action::Magnify),
        text: |s| s.sc_magnify,
        keys: "Z",
    },
    Entry {
        press: (Key::V, NONE),
        action: Some(Action::Replay),
        text: |s| s.sc_replay,
        keys: "V",
    },
    Entry {
        press: (Key::Q, NONE),
        action: Some(Action::CqPlace),
        text: |s| s.sc_cq,
        keys: "Q",
    },
    Entry {
        press: (Key::Space, NONE),
        action: Some(Action::FilePause),
        text: |s| s.sc_file_pause,
        keys: "",
    },
    // the keys of the wide-band view of an IQ file (T43.3c): handled by `wide_wf_ui::wide_key_act`, not by `action_for`
    Entry {
        press: (Key::ArrowUp, NONE),
        action: None,
        text: |s| s.sc_wide_keys,
        keys: "",
    },
];

/// The shortcut list of the window, one line each, with the tuning step of the settings (Hz).
pub fn list_text(step_hz: f64) -> String {
    list_text_in(txt(), step_hz)
}

/// [`list_text`] in the language of `strings`.
pub fn list_text_in(strings: &Strings, step_hz: f64) -> String {
    let step = |n: f64| format!("{}", (step_hz * n * 100.0).round() / 100.0);
    ENTRIES
        .iter()
        .map(|e| {
            let line = (e.text)(strings);
            match e.action {
                Some(Action::FreqSteps(n)) => fill(line, &[&step(n)]),
                _ => line.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The action for a key press, or `None`. Nothing happens while a text field is edited.
pub fn action_for(key: Key, modifiers: Modifiers, text_edit_focused: bool) -> Option<Action> {
    use crate::workspace::Workspace;
    if text_edit_focused {
        return None;
    }
    let step = if modifiers.shift { 5.0 } else { 1.0 };
    let area = modifiers.command || modifiers.alt;
    let view = modifiers.command && !modifiers.alt && !modifiers.shift;
    match key {
        Key::Enter if modifiers.command && modifiers.shift => Some(Action::StartStop),
        Key::Enter if modifiers.command && !modifiers.alt => Some(Action::TuneNext),
        Key::F1 if modifiers.command => Some(Action::About),
        Key::Backspace if modifiers.command => Some(Action::ClearText),
        Key::Comma if modifiers.command => Some(Action::OpenSettings),
        Key::Num1 if area => Some(Action::Workspace(Workspace::Ragchew)),
        Key::Num2 if area => Some(Action::Workspace(Workspace::Contest)),
        Key::Num3 if area => Some(Action::Workspace(Workspace::Dx)),
        Key::Num4 if area => Some(Action::Workspace(Workspace::Learn)),
        Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4
            if !modifiers.command && !modifiers.alt && !modifiers.shift =>
        {
            let i = match key {
                Key::Num1 => 0,
                Key::Num2 => 1,
                Key::Num3 => 2,
                _ => 3,
            };
            Some(Action::LearnQuiz(i))
        }
        Key::B if modifiers.command && modifiers.shift => Some(Action::MarkBadWithText),
        Key::B if modifiers.command => Some(Action::MarkBad),
        Key::C if modifiers.command && modifiers.shift => Some(Action::CopyNewestCall),
        Key::X if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::SwapRoles)
        }
        Key::R if modifiers.command && !modifiers.alt && !modifiers.shift => Some(Action::TuneBack),
        Key::Period if modifiers.command => Some(Action::ToggleCompact),
        Key::T if modifiers.command => Some(Action::ToggleOnTop),
        Key::T if modifiers.is_none() => Some(Action::WfPause),
        Key::M if modifiers.command => Some(Action::ToggleMode),
        Key::Y if modifiers.command => Some(Action::ToggleRtty),
        Key::End if !modifiers.command && !modifiers.alt => Some(Action::ToEnd),
        Key::ArrowLeft if !modifiers.command && !modifiers.alt => Some(Action::FreqSteps(-step)),
        Key::ArrowRight if !modifiers.command && !modifiers.alt => Some(Action::FreqSteps(step)),
        Key::PageUp if !modifiers.command && !modifiers.alt => {
            Some(Action::SdrDial(if modifiers.shift { 10.0 } else { 1.0 }))
        }
        Key::PageDown if !modifiers.command && !modifiers.alt => {
            Some(Action::SdrDial(if modifiers.shift { -10.0 } else { -1.0 }))
        }
        Key::Plus | Key::Equals if !modifiers.command && !modifiers.alt => Some(Action::WfSpeed(1)),
        Key::Minus if !modifiers.command && !modifiers.alt => Some(Action::WfSpeed(-1)),
        Key::ArrowUp if view => Some(Action::WfZoom(1)),
        Key::ArrowDown if view => Some(Action::WfZoom(-1)),
        Key::ArrowLeft if view => Some(Action::WfMove(-1)),
        Key::ArrowRight if view => Some(Action::WfMove(1)),
        Key::Home if view => Some(Action::WfBack),
        Key::ArrowUp if modifiers.shift && !area => Some(Action::WfStep(1)),
        Key::ArrowDown if modifiers.shift && !area => Some(Action::WfStep(-1)),
        Key::OpenBracket if !modifiers.command && !modifiers.alt => Some(Action::LearnLag(-1)),
        Key::CloseBracket if !modifiers.command && !modifiers.alt => Some(Action::LearnLag(1)),
        Key::R if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnShowAll)
        }
        Key::Comma if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnReplay)
        }
        Key::W if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnWord)
        }
        Key::P if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnPause)
        }
        Key::L if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnLive)
        }
        Key::O if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnLoop)
        }
        Key::S if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::LearnSpeed)
        }
        Key::N if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::Sap(ActionKind::Next))
        }
        Key::F if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::Sap(ActionKind::TogglePin))
        }
        Key::K if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::Sap(ActionKind::Skip))
        }
        Key::H if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::Sap(ActionKind::Listen))
        }
        Key::B if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::Sap(ActionKind::Back))
        }
        Key::Z if !modifiers.command && !modifiers.alt && !modifiers.shift => Some(Action::Magnify),
        Key::V if !modifiers.command && !modifiers.alt && !modifiers.shift => Some(Action::Replay),
        Key::Q if !modifiers.command && !modifiers.alt && !modifiers.shift => Some(Action::CqPlace),
        Key::Space if !modifiers.command && !modifiers.alt && !modifiers.shift => {
            Some(Action::FilePause)
        }
        _ => None,
    }
}

/// The keys `action_for` knows about, in the order they are polled.
pub const KEYS: [Key; 42] = [
    Key::Enter,
    Key::F1,
    Key::Backspace,
    Key::Comma,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Period,
    Key::T,
    Key::M,
    Key::Y,
    Key::B,
    Key::C,
    Key::X,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Plus,
    Key::Equals,
    Key::Minus,
    Key::OpenBracket,
    Key::CloseBracket,
    Key::R,
    Key::W,
    Key::P,
    Key::L,
    Key::O,
    Key::S,
    Key::N,
    Key::F,
    Key::K,
    Key::H,
    Key::Z,
    Key::V,
    Key::Q,
    Key::Space,
];

/// The tuning frequency after a step, kept in the allowed range (SPEC: 200-3500 Hz).
pub fn freq_after(freq_hz: f64, delta_hz: f64) -> f64 {
    (freq_hz + delta_hz).clamp(
        cw_engine::waterfall::TUNE_MIN_HZ,
        cw_engine::waterfall::TUNE_MAX_HZ,
    )
}

/// Takes away the key with which `egui` closes the program at once: Ctrl+Q, with Shift too (T67.51). No list of the shortcuts has it, it does not
/// ask, and Q alone opens the places to call CQ: a Ctrl held by mistake ended the reception and the program.
pub fn no_key_quits(ctx: &egui::Context) {
    ctx.options_mut(|o| o.quit_shortcuts.clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plus_and_minus_change_the_waterfall_speed_and_ctrl_keeps_the_text_size() {
        let none = Modifiers::NONE;
        // T38.16: + (also = on the key without shift) and - step the speed of the waterfall
        assert_eq!(action_for(Key::Plus, none, false), Some(Action::WfSpeed(1)));
        assert_eq!(
            action_for(Key::Equals, none, false),
            Some(Action::WfSpeed(1))
        );
        assert_eq!(
            action_for(Key::Minus, none, false),
            Some(Action::WfSpeed(-1))
        );
        // Ctrl with them is the text size, and a text field takes them as text
        assert_eq!(action_for(Key::Plus, Modifiers::COMMAND, false), None);
        assert_eq!(action_for(Key::Minus, Modifiers::COMMAND, false), None);
        assert_eq!(action_for(Key::Minus, none, true), None);
        // the list of the window shows the key once
        assert!(ENTRIES
            .iter()
            .any(|e| e.press == (Key::Plus, none) && e.action == Some(Action::WfSpeed(1))));
    }

    /// The key of every line of the list arrives the way a pressed key does: a key that is not in [`KEYS`] is dropped before `action_for` is asked
    /// (Ctrl with Up, Down and Home, and V did nothing).
    #[test]
    fn the_key_of_every_line_of_the_list_arrives() {
        for e in ENTRIES.iter().filter(|e| e.action.is_some()) {
            let (key, modifiers) = e.press;
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut got = Vec::new();
            let mut out = ctx.run_ui(input, |ui| {
                got = crate::app::pressed_keys(ui.ctx())
                    .into_iter()
                    .filter_map(|(k, m)| action_for(k, m, false))
                    .collect();
            });
            out.textures_delta.clear();
            assert_eq!(
                got,
                e.action.iter().cloned().collect::<Vec<_>>(),
                "{}",
                e.keys
            );
        }
    }

    #[test]
    fn keys_map_to_actions() {
        let none = Modifiers::NONE;
        let start = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(
            action_for(Key::Enter, start, false),
            Some(Action::StartStop)
        );
        // Ctrl+Enter alone tunes the radio (FUNC2.7): it must not stop the decoder, and a text field keeps it
        assert_eq!(
            action_for(Key::Enter, Modifiers::COMMAND, false),
            Some(Action::TuneNext)
        );
        assert_eq!(action_for(Key::Enter, Modifiers::COMMAND, true), None);
        assert_eq!(
            action_for(Key::Enter, Modifiers::COMMAND | Modifiers::ALT, false),
            None
        );
        assert_eq!(
            action_for(Key::F1, Modifiers::COMMAND, false),
            Some(Action::About)
        );
        assert_eq!(action_for(Key::Enter, none, false), None);
        assert_eq!(
            action_for(Key::Backspace, Modifiers::COMMAND, false),
            Some(Action::ClearText)
        );
        assert_eq!(action_for(Key::Backspace, none, false), None);
        // the key of the browsers' address bar does nothing
        assert_eq!(action_for(Key::L, Modifiers::COMMAND, false), None);
        assert_eq!(
            action_for(Key::Comma, Modifiers::COMMAND, false),
            Some(Action::OpenSettings)
        );
        assert_eq!(
            action_for(Key::ArrowLeft, none, false),
            Some(Action::FreqSteps(-1.0))
        );
        assert_eq!(
            action_for(Key::ArrowRight, none, false),
            Some(Action::FreqSteps(1.0))
        );
        assert_eq!(
            action_for(Key::ArrowLeft, Modifiers::SHIFT, false),
            Some(Action::FreqSteps(-5.0))
        );
        assert_eq!(
            action_for(Key::ArrowRight, Modifiers::SHIFT, false),
            Some(Action::FreqSteps(5.0))
        );
        assert_eq!(
            action_for(Key::Period, Modifiers::COMMAND, false),
            Some(Action::ToggleCompact)
        );
        // N1MM's CW keyboard key does nothing
        assert_eq!(action_for(Key::K, Modifiers::COMMAND, false), None);
        assert_eq!(
            action_for(Key::T, Modifiers::COMMAND, false),
            Some(Action::ToggleOnTop)
        );
        assert_eq!(action_for(Key::Period, none, false), None);
        assert_eq!(
            action_for(Key::M, Modifiers::COMMAND, false),
            Some(Action::ToggleMode)
        );
        assert_eq!(action_for(Key::M, none, false), None);
        assert_eq!(action_for(Key::M, Modifiers::COMMAND, true), None);
        assert_eq!(
            action_for(Key::B, Modifiers::COMMAND, false),
            Some(Action::MarkBad)
        );
        assert_eq!(
            action_for(Key::B, Modifiers::COMMAND | Modifiers::SHIFT, false),
            Some(Action::MarkBadWithText)
        );
        // B alone is "back" of the queue of the Contest area (T50.4); the other keys of the queue likewise, never with a modifier or in a field
        assert_eq!(
            action_for(Key::B, none, false),
            Some(Action::Sap(ActionKind::Back))
        );
        for (k, a) in [
            (Key::N, ActionKind::Next),
            (Key::F, ActionKind::TogglePin),
            (Key::K, ActionKind::Skip),
            (Key::H, ActionKind::Listen),
        ] {
            assert_eq!(action_for(k, none, false), Some(Action::Sap(a)));
            assert_eq!(action_for(k, none, true), None);
            assert_eq!(action_for(k, Modifiers::SHIFT, false), None);
        }
        assert_eq!(action_for(Key::B, Modifiers::COMMAND, true), None);
        let c = Modifiers::COMMAND;
        assert_eq!(
            action_for(Key::Num1, c, false),
            Some(Action::Workspace(crate::workspace::Workspace::Ragchew))
        );
        assert_eq!(
            action_for(Key::Num2, c, false),
            Some(Action::Workspace(crate::workspace::Workspace::Contest))
        );
        assert_eq!(
            action_for(Key::Num3, c, false),
            Some(Action::Workspace(crate::workspace::Workspace::Dx))
        );
        // 1 alone is the first answer of the quiz (T49.12), not an area
        assert_eq!(
            action_for(Key::Num1, none, false),
            Some(Action::LearnQuiz(0))
        );
        assert_eq!(action_for(Key::A, none, false), None);
    }

    #[test]
    fn every_listed_shortcut_has_a_handler_and_every_handler_is_listed() {
        // each line of the list gives its action when its key is pressed
        for e in &ENTRIES {
            if let Some(action) = e.action {
                assert_eq!(
                    action_for(e.press.0, e.press.1, false),
                    Some(action),
                    "{}",
                    e.keys
                );
            }
        }
        // every key and modifier combination that does something is in the list
        let listed: Vec<Action> = ENTRIES.iter().filter_map(|e| e.action).collect();
        let kind = |a: &Action| std::mem::discriminant(a);
        let mods = [
            Modifiers::NONE,
            Modifiers::SHIFT,
            Modifiers::COMMAND,
            Modifiers::COMMAND | Modifiers::SHIFT,
            Modifiers::ALT,
        ];
        for key in KEYS {
            for m in mods {
                if let Some(a) = action_for(key, m, false) {
                    assert!(
                        listed.iter().any(|l| kind(l) == kind(&a)),
                        "{key:?} {m:?} does {a:?} but the list does not say so"
                    );
                }
            }
        }
        // no unmodified function key (they belong to the contest logger)
        for m in [Modifiers::NONE, Modifiers::SHIFT] {
            for k in [Key::F1, Key::F5, Key::Enter, Key::Backspace, Key::Period] {
                assert_eq!(action_for(k, m, false), None, "{k:?} {m:?}");
            }
        }
        // the lines start with the keys they name, in both languages, and the step is filled in
        for strings in [&crate::strings::PL, &crate::strings::EN] {
            for e in &ENTRIES {
                assert!((e.text)(strings).starts_with(e.keys), "{}", e.keys);
            }
            let text = list_text_in(strings, 5.0);
            assert!(!text.contains("{}"), "{text}");
            assert!(
                text.contains("-/+ 5 Hz") && text.contains("-/+ 25 Hz"),
                "{text}"
            );
            assert_eq!(text.lines().count(), ENTRIES.len());
        }
    }

    #[test]
    fn alt_with_a_digit_picks_the_area_as_on_the_page() {
        use crate::workspace::Workspace;
        assert_eq!(
            action_for(Key::Num2, Modifiers::ALT, false),
            Some(Action::Workspace(Workspace::Contest))
        );
    }

    #[test]
    fn ctrl_shift_c_copies_the_newest_call_and_plain_c_does_nothing() {
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(action_for(Key::C, cs, false), Some(Action::CopyNewestCall));
        assert_eq!(action_for(Key::C, Modifiers::COMMAND, false), None);
        assert_eq!(action_for(Key::C, Modifiers::NONE, false), None);
        assert_eq!(action_for(Key::C, cs, true), None);
        assert!(KEYS.contains(&Key::C));
    }

    #[test]
    fn the_keys_one_to_four_answer_the_quiz_and_with_ctrl_or_alt_they_are_the_areas() {
        // T49.12: 1 to 4 alone answer; Ctrl or Alt with them still switch the area; a text field takes them as digits
        let none = Modifiers::NONE;
        for (n, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4]
            .into_iter()
            .enumerate()
        {
            assert_eq!(action_for(key, none, false), Some(Action::LearnQuiz(n)));
            assert!(matches!(
                action_for(key, Modifiers::COMMAND, false),
                Some(Action::Workspace(_))
            ));
            assert!(matches!(
                action_for(key, Modifiers::ALT, false),
                Some(Action::Workspace(_))
            ));
            assert_eq!(action_for(key, Modifiers::SHIFT, false), None);
            assert_eq!(action_for(key, none, true), None);
        }
        assert_eq!(action_for(Key::Num5, none, false), None);
    }

    #[test]
    fn x_swaps_the_roles_of_the_exchange_and_only_without_modifiers() {
        // T38.19: X alone; with Shift, Ctrl or Alt it is not the swap, and a text field takes it as a letter
        let none = Modifiers::NONE;
        assert_eq!(action_for(Key::X, none, false), Some(Action::SwapRoles));
        assert_eq!(action_for(Key::X, Modifiers::SHIFT, false), None);
        assert_eq!(action_for(Key::X, Modifiers::COMMAND, false), None);
        assert_eq!(action_for(Key::X, Modifiers::ALT, false), None);
        assert_eq!(action_for(Key::X, none, true), None);
        assert!(KEYS.contains(&Key::X));
    }

    #[test]
    fn page_keys_move_the_sdr_dial_by_one_or_ten_kilohertz() {
        let none = Modifiers::NONE;
        assert_eq!(
            action_for(Key::PageUp, none, false),
            Some(Action::SdrDial(1.0))
        );
        assert_eq!(
            action_for(Key::PageDown, none, false),
            Some(Action::SdrDial(-1.0))
        );
        assert_eq!(
            action_for(Key::PageUp, Modifiers::SHIFT, false),
            Some(Action::SdrDial(10.0))
        );
        assert_eq!(
            action_for(Key::PageDown, Modifiers::SHIFT, false),
            Some(Action::SdrDial(-10.0))
        );
        assert_eq!(action_for(Key::PageUp, Modifiers::COMMAND, false), None);
        assert_eq!(action_for(Key::PageUp, none, true), None);
        assert!(KEYS.contains(&Key::PageUp) && KEYS.contains(&Key::PageDown));
    }

    #[test]
    fn the_list_is_the_same_as_the_one_the_page_shows() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        for (name, strings, band) in [
            (
                "shortcuts-pl.txt",
                &crate::strings::PL,
                ", w trybie „Pasmo” całe pasmo",
            ),
            (
                "shortcuts-en.txt",
                &crate::strings::EN,
                ", in Band mode to the whole band",
            ),
        ] {
            let want = std::fs::read_to_string(dir.join(name)).unwrap();
            // the page has the program-only lines out (the full window on top is a window of the system; the keys that tune the radio
            // come to the page with FUNC2.11), and its Ctrl+Home says nothing of the Band mode, which it has not
            let ours: String = list_text_in(strings, 10.0)
                .lines()
                .filter(|l| {
                    !["Ctrl+T ", "Ctrl+Enter ", "Ctrl+R "]
                        .iter()
                        .any(|k| l.starts_with(k))
                })
                .map(|l| {
                    if l == strings.sc_wf_back {
                        l.strip_suffix(band).unwrap()
                    } else {
                        l
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(ours, want.trim_end(), "{name}");
        }
    }

    #[test]
    fn space_pauses_the_file_and_only_without_modifiers() {
        let none = Modifiers::NONE;
        assert_eq!(action_for(Key::Space, none, false), Some(Action::FilePause));
        assert_eq!(action_for(Key::Space, none, true), None);
        for m in [Modifiers::SHIFT, Modifiers::COMMAND, Modifiers::ALT] {
            assert_eq!(action_for(Key::Space, m, false), None);
        }
        assert!(KEYS.contains(&Key::Space));
    }

    #[test]
    fn nothing_happens_while_a_field_is_edited() {
        for k in KEYS {
            assert_eq!(action_for(k, Modifiers::COMMAND, true), None);
            assert_eq!(action_for(k, Modifiers::NONE, true), None);
        }
    }

    #[test]
    fn frequency_stays_in_range() {
        assert!((freq_after(600.0, 10.0) - 610.0).abs() < 1e-9);
        assert!((freq_after(205.0, -50.0) - 200.0).abs() < 1e-9);
        assert!((freq_after(3490.0, 50.0) - 3500.0).abs() < 1e-9);
        // the limits of the old range (300-1500 Hz) are no limits now
        assert!((freq_after(305.0, -50.0) - 255.0).abs() < 1e-9);
        assert!((freq_after(1490.0, 50.0) - 1540.0).abs() < 1e-9);
        // a tuning saved with the old range stays as it is
        assert!((freq_after(1500.0, 0.0) - 1500.0).abs() < 1e-9);
    }
}
