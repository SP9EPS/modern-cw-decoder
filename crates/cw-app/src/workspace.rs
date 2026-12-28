//! The four work areas (T15.13, M49): Ragchew, Contest, DX and Learn. Each keeps its own context settings,
//! text size, side card and waterfall height; switching changes the profile of a running engine
//! without stopping it or clearing the text.
//!
//! In the `Settings` struct the flat fields (`profile`, `context`, `text_size_pt`, ...) always hold
//! the values of the active area, so the rest of the program reads them as before; the stored
//! copies of the areas live in `Settings::workspaces` and are brought up to date when the file is
//! written and when the area is switched.

use crate::settings::{ExchangeChoice, ProfileChoice, Settings};
use serde::{Deserialize, Serialize};

pub use cw_lang::workspace::Workspace;

/// The area that goes with a profile (General is Ragchew), used to migrate old files.
pub fn of_profile(p: ProfileChoice) -> Workspace {
    match p {
        ProfileChoice::General => Workspace::Ragchew,
        ProfileChoice::Contest => Workspace::Contest,
        ProfileChoice::Dx => Workspace::Dx,
    }
}

/// The context profile of an area: the profile follows the area (P1 of the review of 2026-11-29).
pub fn profile_of(w: Workspace) -> ProfileChoice {
    match w {
        Workspace::Ragchew => ProfileChoice::General,
        Workspace::Contest => ProfileChoice::Contest,
        Workspace::Dx => ProfileChoice::Dx,
        // the learning area reads with the general profile (M49)
        Workspace::Learn => ProfileChoice::General,
    }
}

/// The settings that belong to one area.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSettings {
    /// Revise finished transmissions with the language model.
    pub context: bool,
    /// Context profile.
    pub profile: ProfileChoice,
    /// Contest of the catalogue (by id; empty = custom).
    pub contest_id: String,
    /// Exchange format of the custom contest.
    pub exchange: ExchangeChoice,
    /// List file of the `list` exchange.
    pub exchange_list_path: String,
    /// The expedition's callsign of the DX profile.
    pub dx_call: String,
    /// Size of the decoded text, points.
    pub text_size_pt: f32,
    /// The card of the side panel: `qso` (notepad), `exchange` or `dx`.
    pub side_card: String,
    /// Height of the waterfall, points.
    pub waterfall_px: f32,
    /// Height of the waterfall in the horizontal view, points; `None` is the area's default (T39.40).
    pub waterfall_px_h: Option<f32>,
    /// Width of the side panel with the cards, points (T39.4).
    pub side_px: f32,
    /// Show the time of each transmission.
    pub paragraph_timestamps: bool,
}

impl WorkspaceSettings {
    /// The defaults of an area (T15.13).
    pub fn defaults_of(w: Workspace) -> WorkspaceSettings {
        let (profile, text, card, wf) = match w {
            Workspace::Ragchew => (ProfileChoice::General, 24.0, "qso", 110.0),
            Workspace::Contest => (ProfileChoice::Contest, 20.0, "exchange", 150.0),
            Workspace::Dx => (ProfileChoice::Dx, 20.0, "dx", 190.0),
            // no side card: the text of the learner has the width (M49)
            Workspace::Learn => (ProfileChoice::General, 24.0, "none", 140.0),
        };
        WorkspaceSettings {
            context: true,
            profile,
            contest_id: String::new(),
            exchange: ExchangeChoice::Any,
            exchange_list_path: String::new(),
            dx_call: String::new(),
            text_size_pt: text,
            side_card: card.into(),
            waterfall_px: wf,
            waterfall_px_h: None,
            side_px: crate::settings::SIDE_PX_DEFAULT,
            paragraph_timestamps: true,
        }
    }

    /// Limits the numbers like the settings file does on loading.
    pub fn sanitized(mut self) -> WorkspaceSettings {
        self.text_size_pt = if self.text_size_pt.is_finite() {
            self.text_size_pt.clamp(12.0, 48.0)
        } else {
            20.0
        };
        self.waterfall_px = if self.waterfall_px.is_finite() {
            self.waterfall_px.clamp(60.0, 400.0)
        } else {
            170.0
        };
        self.waterfall_px_h = self
            .waterfall_px_h
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(60.0, 400.0));
        self.side_px = crate::settings::clamp_side_px(self.side_px);
        self.dx_call = self.dx_call.trim().to_uppercase();
        if !matches!(self.side_card.as_str(), "qso" | "exchange" | "dx" | "none") {
            self.side_card = "qso".into();
        }
        self
    }
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        WorkspaceSettings::defaults_of(Workspace::Ragchew)
    }
}

/// The stored settings of the four areas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspaces {
    /// Ragchew.
    pub ragchew: WorkspaceSettings,
    /// Contest.
    pub contest: WorkspaceSettings,
    /// DX.
    pub dx: WorkspaceSettings,
    /// Learn on Air (M49); absent in files written before it (the defaults then).
    pub learn: WorkspaceSettings,
}

impl Default for Workspaces {
    fn default() -> Self {
        Workspaces {
            ragchew: WorkspaceSettings::defaults_of(Workspace::Ragchew),
            contest: WorkspaceSettings::defaults_of(Workspace::Contest),
            dx: WorkspaceSettings::defaults_of(Workspace::Dx),
            learn: WorkspaceSettings::defaults_of(Workspace::Learn),
        }
    }
}

impl Workspaces {
    /// The settings of one area.
    pub fn get(&self, w: Workspace) -> &WorkspaceSettings {
        match w {
            Workspace::Ragchew => &self.ragchew,
            Workspace::Contest => &self.contest,
            Workspace::Dx => &self.dx,
            Workspace::Learn => &self.learn,
        }
    }

    /// The settings of one area, to change.
    pub fn get_mut(&mut self, w: Workspace) -> &mut WorkspaceSettings {
        match w {
            Workspace::Ragchew => &mut self.ragchew,
            Workspace::Contest => &mut self.contest,
            Workspace::Dx => &mut self.dx,
            Workspace::Learn => &mut self.learn,
        }
    }
}

/// The height of the waterfall in the horizontal view when the area has not set one (T39.40): the Ragchew picture is taller
/// (the tones are read along the time), the other areas keep theirs.
pub fn horizontal_px_default(w: Workspace) -> f32 {
    match w {
        Workspace::Ragchew => 170.0,
        Workspace::Contest => 150.0,
        Workspace::Dx => 190.0,
        Workspace::Learn => 170.0,
    }
}

impl Settings {
    /// The active area.
    pub fn workspace_kind(&self) -> Workspace {
        Workspace::parse(&self.workspace)
    }

    /// The reveal setting of the learning area (M49): the unit and the delay, limited to the range of the unit.
    pub fn learn_reveal(&self) -> cw_lang::reveal::RevealConfig {
        cw_lang::reveal::RevealConfig::new(
            cw_lang::reveal::RevealUnit::parse(&self.learn_unit),
            self.learn_lag,
        )
    }

    /// The limits of the learner for the "Stations" card (M49, T49.8): the maximum speed and the minimum strength, put into their ranges.
    pub fn learn_limits(&self) -> cw_lang::station_grade::Limits {
        cw_lang::station_grade::Limits {
            max_wpm: self.learn_max_wpm,
            min_snr_db: self.learn_min_snr,
        }
        .sanitized()
    }

    /// The preferences of Smart S&P (M50, T50.3): the own speed put into its range and the strategy (`easy` for a name that is not known).
    pub fn sap_profile(&self) -> cw_lang::sap::Profile {
        cw_lang::sap::Profile {
            own_wpm: self.sap_own_wpm,
            strategy: cw_lang::sap::Strategy::parse(&self.sap_strategy)
                .unwrap_or(cw_lang::sap::Strategy::Easy),
        }
        .sanitized()
    }

    /// The height of the waterfall panel for the orientation on the screen (T39.40): the vertical height of the area, or its
    /// horizontal one (the set value, else the default of the area).
    pub fn panel_px(&self) -> f32 {
        if self.wf_orient == "horizontal" {
            self.waterfall_px_h
                .unwrap_or_else(|| horizontal_px_default(self.workspace_kind()))
        } else {
            self.waterfall_px
        }
    }

    /// The default height of the waterfall panel in a window `window_h` points high (S-3): in a window shorter than 500 points
    /// the default of the horizontal view is at most 30% of it, so the callsigns and the text keep their rows (at 1280x420 the
    /// chips were cut in half). A height the user set is kept as it is; so is any default in a taller window.
    pub fn panel_px_for_window(&self, window_h: f32) -> f32 {
        let h = self.panel_px();
        if self.wf_orient == "horizontal" && self.waterfall_px_h.is_none() && window_h < 500.0 {
            h.min(window_h * 0.3).max(60.0)
        } else {
            h
        }
    }

    /// The flat fields (the active area's current values) as an area record.
    pub fn flat_workspace(&self) -> WorkspaceSettings {
        WorkspaceSettings {
            context: self.context,
            profile: self.profile,
            contest_id: self.contest_id.clone(),
            exchange: self.exchange,
            exchange_list_path: self.exchange_list_path.clone(),
            dx_call: self.dx_call.clone(),
            text_size_pt: self.text_size_pt,
            side_card: self.side_card.clone(),
            waterfall_px: self.waterfall_px,
            waterfall_px_h: self.waterfall_px_h,
            side_px: self.side_px,
            paragraph_timestamps: self.paragraph_timestamps,
        }
    }

    /// Makes an area's values the flat ones.
    fn load_flat(&mut self, w: &WorkspaceSettings) {
        self.context = w.context;
        self.profile = w.profile;
        self.contest_id = w.contest_id.clone();
        self.exchange = w.exchange;
        self.exchange_list_path = w.exchange_list_path.clone();
        self.dx_call = w.dx_call.clone();
        self.text_size_pt = w.text_size_pt;
        self.side_card = w.side_card.clone();
        self.waterfall_px = w.waterfall_px;
        self.waterfall_px_h = w.waterfall_px_h;
        self.side_px = w.side_px;
        self.paragraph_timestamps = w.paragraph_timestamps;
    }

    /// Stores the flat fields in the record of the active area.
    pub fn sync_workspace_store(&mut self) {
        let kind = self.workspace_kind();
        let flat = self.flat_workspace();
        *self
            .workspaces
            .get_or_insert_with(Workspaces::default)
            .get_mut(kind) = flat;
    }

    /// Switches to another area: the flat values go to the area being left, the flat fields take
    /// the values of the new one.
    pub fn switch_workspace(&mut self, to: Workspace) {
        if to == self.workspace_kind() {
            return;
        }
        self.sync_workspace_store();
        let next = self
            .workspaces
            .get_or_insert_with(Workspaces::default)
            .get(to)
            .clone()
            .sanitized();
        self.load_flat(&next);
        self.profile = profile_of(to);
        self.workspace = to.as_str().into();
    }

    /// After loading a file. A file without areas (written before T15.13) keeps its flat values
    /// in the area that matches its profile (General: Ragchew) and the other areas get their
    /// defaults; a file with areas takes the flat values from the active one.
    pub fn normalize_workspaces(&mut self) {
        match self.workspaces.take() {
            None => {
                let kind = of_profile(self.profile);
                self.workspace = kind.as_str().into();
                let mut all = Workspaces::default();
                *all.get_mut(kind) = self.flat_workspace().sanitized();
                self.workspaces = Some(all);
            }
            Some(mut all) => {
                let kind = self.workspace_kind();
                for w in Workspace::ALL {
                    let s = all.get(w).clone().sanitized();
                    *all.get_mut(w) = s;
                }
                // the profile follows the area; an old file may have kept another one in it
                for w in Workspace::ALL {
                    all.get_mut(w).profile = profile_of(w);
                }
                self.load_flat(&all.get(kind).clone());
                self.workspace = kind.as_str().into();
                self.workspaces = Some(all);
            }
        }
    }
}

impl crate::app::CwApp {
    /// `[` and `]` in the Learn area: the reveal delay one step (a character or a word) less or more, within the range of the unit.
    pub(crate) fn learn_step_lag(&mut self, delta: i32) {
        let cfg = self.extra.learn_reveal();
        if cfg.unit == cw_lang::reveal::RevealUnit::Blind {
            return; // the blind mode has no delay to step
        }
        let lag = (i32::from(cfg.lag) + delta).clamp(0, i32::from(cfg.unit.max_lag()));
        self.extra.learn_lag = u8::try_from(lag).unwrap_or(cfg.lag);
        self.sync_learn();
    }

    /// Hands the learning view the settings of the area (the delay, the unit, the mask).
    pub(crate) fn sync_learn(&mut self) {
        let cfg = if self.extra.learn_mask {
            self.extra.learn_reveal()
        } else {
            cw_lang::reveal::RevealConfig::new(self.extra.learn_reveal().unit, 0)
        };
        self.state.learn.set_config(cfg);
        self.state.stations.set_limits(self.extra.learn_limits());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limits of the "Stations" card (T49.8): an old file gives the middle level, numbers out of range are put into it.
    /// The profile of Smart S&P (M50, T50.3): an old file gives the middle level and the easy strategy; a speed out of range and a name that is
    /// not known are put right.
    #[test]
    fn the_sap_profile_comes_from_the_settings_within_its_range() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.sap_profile(), cw_lang::sap::Profile::default());
        let s = Settings {
            sap_own_wpm: 500.0,
            sap_strategy: "loud".into(),
            ..Settings::default()
        };
        let p = s.sap_profile();
        assert_eq!(
            (p.own_wpm, p.strategy),
            (60.0, cw_lang::sap::Strategy::Easy)
        );
        let q = Settings {
            sap_own_wpm: f32::NAN,
            sap_strategy: "quiet".into(),
            ..Settings::default()
        };
        assert_eq!(q.sap_profile().own_wpm, 18.0);
        assert_eq!(q.sap_profile().strategy, cw_lang::sap::Strategy::Quiet);
    }

    #[test]
    fn the_limits_of_the_learner_come_from_the_settings_within_their_ranges() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            old.learn_limits(),
            cw_lang::station_grade::Limits::default()
        );
        let s = Settings {
            learn_max_wpm: 500.0,
            learn_min_snr: f32::NAN,
            ..Settings::default()
        };
        let l = s.learn_limits();
        assert_eq!(
            (l.max_wpm, l.min_snr_db),
            (60.0, cw_lang::station_grade::S5_DB)
        );
    }

    #[test]
    fn the_panel_height_is_the_horizontal_one_only_in_the_horizontal_view() {
        // T39.40: the horizontal height of an area is its default until the user sets one; the vertical one is unchanged
        let mut s = Settings {
            workspace: "ragchew".into(),
            wf_orient: "vertical".into(),
            ..Settings::default()
        };
        assert_eq!(s.panel_px(), 110.0);
        s.wf_orient = "horizontal".into();
        assert_eq!(s.panel_px(), 170.0, "the default of the ragchew area");
        s.waterfall_px_h = Some(220.0);
        assert_eq!(s.panel_px(), 220.0, "a value the user set is kept");
        s.wf_orient = "vertical".into();
        assert_eq!(s.panel_px(), 110.0, "the vertical height does not change");
        // S-3: in a short window the default of the horizontal view is at most 30% of it; a set height is kept
        s.wf_orient = "horizontal".into();
        s.waterfall_px_h = None;
        assert!(
            (s.panel_px_for_window(420.0) - 126.0).abs() < 1e-3,
            "{}",
            s.panel_px_for_window(420.0)
        );
        assert_eq!(
            s.panel_px_for_window(720.0),
            170.0,
            "a taller window keeps the default"
        );
        s.waterfall_px_h = Some(220.0);
        assert_eq!(
            s.panel_px_for_window(420.0),
            220.0,
            "a height the user set is kept"
        );
    }

    #[test]
    fn the_defaults_of_the_areas_follow_the_task() {
        let r = WorkspaceSettings::defaults_of(Workspace::Ragchew);
        let c = WorkspaceSettings::defaults_of(Workspace::Contest);
        let d = WorkspaceSettings::defaults_of(Workspace::Dx);
        assert_eq!(
            (r.profile, c.profile, d.profile),
            (
                ProfileChoice::General,
                ProfileChoice::Contest,
                ProfileChoice::Dx
            )
        );
        assert_eq!(
            (r.text_size_pt, c.text_size_pt, d.text_size_pt),
            (24.0, 20.0, 20.0)
        );
        assert_eq!(
            (r.waterfall_px, c.waterfall_px, d.waterfall_px),
            (110.0, 150.0, 190.0)
        );
        assert_eq!(
            (
                horizontal_px_default(Workspace::Ragchew),
                horizontal_px_default(Workspace::Contest),
                horizontal_px_default(Workspace::Dx)
            ),
            (170.0, 150.0, 190.0),
            "the ragchew picture is taller in the horizontal view (T39.40)"
        );
        assert_eq!(
            (
                r.side_card.as_str(),
                c.side_card.as_str(),
                d.side_card.as_str()
            ),
            ("qso", "exchange", "dx")
        );
        assert!(r.context && c.context && d.context && r.paragraph_timestamps);
    }

    #[test]
    fn names_round_trip() {
        for w in Workspace::ALL {
            assert_eq!(Workspace::parse(w.as_str()), w);
        }
        assert_eq!(Workspace::parse("??"), Workspace::Ragchew);
        assert_eq!(of_profile(ProfileChoice::General), Workspace::Ragchew);
        assert_eq!(of_profile(ProfileChoice::Contest), Workspace::Contest);
        assert_eq!(of_profile(ProfileChoice::Dx), Workspace::Dx);
    }

    fn old(json: &str) -> Settings {
        // as `load_checked` does: parse, limit, then sort into areas
        let mut s = serde_json::from_str::<Settings>(json).unwrap().sanitized();
        s.normalize_workspaces();
        s
    }

    #[test]
    fn an_old_file_has_the_learn_area_and_its_settings_at_the_defaults() {
        // M49: a file written before the Learn area has neither the area nor the three settings
        let s = old(r#"{"workspace": "dx", "workspaces": {"dx": {"profile": "dx"}}}"#);
        assert_eq!(s.workspace, "dx");
        assert_eq!(
            s.workspaces.as_ref().unwrap().learn,
            WorkspaceSettings::defaults_of(Workspace::Learn)
        );
        assert_eq!(profile_of(Workspace::Learn), ProfileChoice::General);
        assert_eq!(
            s.learn_reveal(),
            cw_lang::reveal::RevealConfig::new(cw_lang::reveal::RevealUnit::Words, 1)
        );
        assert!(s.learn_mask);
        // T49.10: the own tone is on at 600 Hz in a file that has no setting of it
        assert!(s.learn_tone_on && (s.learn_tone_hz - 600.0).abs() < 1e-6);
        // T49.22, T56.7: the "Stations" card is folded in a file that has no setting of it, and an open one comes back open
        assert!(s.learn_stations_collapsed);
        let open = old(r#"{"learn_stations_collapsed": false}"#);
        assert!(!open.learn_stations_collapsed);
        // T56.7: the panels "Sound" and "Hints" are folded in a file that has no setting of them
        assert!(!s.learn_sound_open && !s.learn_aids_open);
        // a file of the Learn area comes back as it was, the delay limited to the range of the unit
        let s = old(
            r#"{"workspace": "learn", "workspaces": {"learn": {}}, "learn_unit": "words", "learn_lag": 99, "learn_mask": false}"#,
        );
        assert_eq!(s.workspace_kind(), Workspace::Learn);
        assert_eq!(s.profile, ProfileChoice::General);
        assert_eq!(s.learn_lag, cw_lang::reveal::MAX_LAG_WORDS);
        assert!(!s.learn_mask);
    }

    #[test]
    fn an_old_general_file_lands_in_ragchew_without_losing_data() {
        let s = old(
            r#"{"context": false, "profile": "general", "text_size_pt": 30.0, "target_hz": 640.0}"#,
        );
        assert_eq!(s.workspace, "ragchew");
        assert!(!s.context && (s.text_size_pt - 30.0).abs() < 1e-6);
        let w = s.workspaces.as_ref().unwrap();
        assert!(!w.ragchew.context && (w.ragchew.text_size_pt - 30.0).abs() < 1e-6);
        assert_eq!(
            w.contest,
            WorkspaceSettings::defaults_of(Workspace::Contest)
        );
        assert_eq!(w.dx, WorkspaceSettings::defaults_of(Workspace::Dx));
        assert!((s.target_hz - 640.0).abs() < 1e-9);
    }

    #[test]
    fn an_old_contest_file_keeps_the_contest_and_the_exchange() {
        let s = old(
            r#"{"context": true, "profile": "contest", "contest_id": "cqww-cw", "exchange": "zone"}"#,
        );
        assert_eq!(s.workspace, "contest");
        let c = &s.workspaces.as_ref().unwrap().contest;
        assert_eq!(
            (c.contest_id.as_str(), c.exchange, c.profile),
            ("cqww-cw", ExchangeChoice::Zone, ProfileChoice::Contest)
        );
        assert_eq!(s.contest_id, "cqww-cw");
        assert_eq!(
            s.workspaces.as_ref().unwrap().ragchew,
            WorkspaceSettings::defaults_of(Workspace::Ragchew)
        );
    }

    #[test]
    fn an_old_dx_file_keeps_the_callsign() {
        let s = old(r#"{"context": true, "profile": "dx", "dx_call": "3b9fr"}"#);
        assert_eq!(s.workspace, "dx");
        assert_eq!(s.workspaces.as_ref().unwrap().dx.dx_call, "3B9FR");
        assert_eq!(s.dx_call, "3B9FR");
    }

    #[test]
    fn a_new_file_takes_the_flat_values_from_the_active_area() {
        let json = r#"{"workspace": "contest", "text_size_pt": 11.0,
            "workspaces": {"contest": {"profile": "contest", "text_size_pt": 33.0, "contest_id": "x"}}}"#;
        let s = old(json);
        assert_eq!(s.workspace, "contest");
        assert!(
            (s.text_size_pt - 33.0).abs() < 1e-6,
            "the flat copy is overwritten by the area"
        );
        assert_eq!(s.contest_id, "x");
        // an area missing from the file gets its defaults
        assert_eq!(
            s.workspaces.as_ref().unwrap().dx,
            WorkspaceSettings::defaults_of(Workspace::Dx)
        );
    }

    #[test]
    fn switching_keeps_each_area_apart() {
        let mut s = Settings::default();
        s.normalize_workspaces();
        assert_eq!(s.workspace, "ragchew");
        s.text_size_pt = 30.0;
        s.dx_call = "SP9XYZ".into();
        s.switch_workspace(Workspace::Contest);
        assert_eq!(s.workspace, "contest");
        assert_eq!(s.profile, ProfileChoice::Contest);
        assert!(
            (s.text_size_pt - 20.0).abs() < 1e-6,
            "the contest's own size"
        );
        assert_eq!(
            s.dx_call, "",
            "the contest does not see the ragchew callsign"
        );
        s.contest_id = "cqww-cw".into();
        s.switch_workspace(Workspace::Dx);
        assert_eq!(s.profile, ProfileChoice::Dx);
        assert!((s.waterfall_px - 190.0).abs() < 1e-6);
        s.switch_workspace(Workspace::Ragchew);
        assert!(
            (s.text_size_pt - 30.0).abs() < 1e-6,
            "back in ragchew: what was set there"
        );
        assert_eq!(s.dx_call, "SP9XYZ");
        s.switch_workspace(Workspace::Contest);
        assert_eq!(s.contest_id, "cqww-cw");
        // a change in one area leaves the others alone
        let w = s.workspaces.as_ref().unwrap();
        assert_eq!(w.dx, WorkspaceSettings::defaults_of(Workspace::Dx));
    }

    #[test]
    fn saving_writes_the_active_areas_current_values() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-ws-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.switch_workspace(Workspace::Dx);
        s.dx_call = "ZL7DX".into();
        s.save(&d.join("s.json")).unwrap();
        let back = Settings::load_checked(&d.join("s.json")).0;
        assert_eq!(back.workspace, "dx");
        assert_eq!(back.dx_call, "ZL7DX");
        assert_eq!(back.workspaces.as_ref().unwrap().dx.dx_call, "ZL7DX");
        assert_eq!(
            back.workspaces.as_ref().unwrap().ragchew.profile,
            ProfileChoice::General
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_workspace_record_is_limited_like_the_flat_fields() {
        let w = WorkspaceSettings {
            text_size_pt: 99.0,
            waterfall_px: f32::NAN,
            dx_call: " sp9xyz ".into(),
            side_card: "nonsense".into(),
            ..WorkspaceSettings::default()
        }
        .sanitized();
        assert_eq!(
            (w.text_size_pt, w.dx_call.as_str(), w.side_card.as_str()),
            (48.0, "SP9XYZ", "qso")
        );
        assert!((w.waterfall_px - 170.0).abs() < 1e-6);
    }
}
