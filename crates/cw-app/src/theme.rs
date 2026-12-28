//! Colours and widget style (T15.3): two palettes, every colour of the window comes from here.
//! The only other place with literal colours is the waterfall's colour map.

use egui::Color32;

/// A colour from `0xRRGGBB`.
const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Corner radius of widgets, points.
pub const WIDGET_RADIUS: u8 = 6;
/// The grid of the spacing, points (T51.4, the same as the page's `--calm-1` ... `--calm-5`): 4, 8, 12, 16, 24.
pub const GRID: [f32; 5] = [4.0, 8.0, 12.0, 16.0, 24.0];
/// Spacing between items, points (x, y).
pub const ITEM_SPACING: (f32, f32) = (GRID[1], GRID[1]);
/// Margin of windows and dialogs, points.
pub const PANEL_MARGIN: i8 = 12;
/// The margin of the content of the main window (the bar, the text, the cards, the footer), points: 16 on the desktop.
pub const CONTENT_MARGIN: i8 = 16;
/// The least height of a button or a field, points (the page's `min-height: 28px`).
pub const CONTROL_HEIGHT: f32 = 28.0;
/// The size of the type of buttons and fields, points; captions are `Theme::caption_pt` (12), the headings of the cards 14.
pub const BODY_PT: f32 = 13.0;
/// The size of the headings of the cards, points.
pub const CARD_HEADING_PT: f32 = 14.0;
/// The least size of a target that is touched or clicked, points (M66, T66.2; the page's `--touch`): a chip, a segment, a tile, a card header.
pub const TOUCH_MIN: f32 = 44.0;
/// The time of the change of a colour of a control, seconds (the page's 120 ms).
pub const TRANSITION_S: f32 = 0.12;

/// Which palette the operator chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    /// Dark palette (default).
    Dark,
    /// Light palette.
    Light,
    /// Follow the operating system.
    System,
    /// Black and white with strong colours (high contrast).
    Contrast,
    /// A dim, warm palette for operating at night: all text and the chrome are dimmed together and
    /// the waterfall is tinted and darkened (display only).
    Night,
}

impl ThemeChoice {
    /// Parses the settings value; unknown text gives the default (dark).
    pub fn parse(s: &str) -> Self {
        match s {
            "light" => ThemeChoice::Light,
            "system" => ThemeChoice::System,
            "contrast" => ThemeChoice::Contrast,
            "night" => ThemeChoice::Night,
            _ => ThemeChoice::Dark,
        }
    }

    /// The value stored in the settings file.
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
            ThemeChoice::System => "system",
            ThemeChoice::Contrast => "contrast",
            ThemeChoice::Night => "night",
        }
    }

    /// The preference handed to `egui`.
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            ThemeChoice::Dark | ThemeChoice::Contrast | ThemeChoice::Night => {
                egui::ThemePreference::Dark
            }
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::System => egui::ThemePreference::System,
        }
    }
}

/// The palette (the roles of the colours in the operator-assistant design).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Window background.
    pub bg_window: Color32,
    /// Panels.
    pub bg_panel: Color32,
    /// Buttons and fields.
    pub bg_widget: Color32,
    /// Separators and frames.
    pub line: Color32,
    /// Certain text.
    pub text: Color32,
    /// Uncertain text and labels.
    pub text_dim: Color32,
    /// Unreadable `?` and time stamps.
    pub text_faint: Color32,
    /// The text of a dimmed (low-confidence) transmission, B2: `text_faint` in the dark and light palettes, a colour of its own in
    /// the contrast and night ones, where `text_faint` is too close to `text` (1.25 : 1 and 1.5 : 1) for the dimming to be seen.
    pub text_dimmed: Color32,
    /// Callsigns.
    pub call: Color32,
    /// Callsigns in the text: the ground behind a finished callsign (T23.2), so it reads apart from the procedural words.
    pub call_bg: Color32,
    /// Own callsign, foreground.
    pub mycall_fg: Color32,
    /// Own callsign, background.
    pub mycall_bg: Color32,
    /// Procedural words.
    pub proc_word: Color32,
    /// Alternative reading.
    pub alt: Color32,
    /// Good state.
    pub ok: Color32,
    /// The colour of the group "window to call" of the scoring (M66, T66.2): the colour of a good state, darker in the light palette so that it reaches 4.5 : 1 on
    /// the ground of a control too.
    pub group_window: Color32,
    /// The colour of the group "get ready": the colour of a warning, darker in the light palette.
    pub group_prepare: Color32,
    /// Warnings and context changes.
    pub warn: Color32,
    /// The mark and the value of a zone that does not fit its sender (L7-P3): the colour of the warning, except at night, where
    /// the whole palette is amber and the mark needs a hue of its own (a red-orange, still without blue).
    pub zone_warn: Color32,
    /// Errors and overload.
    pub error: Color32,
    /// Recording.
    pub rec: Color32,
    /// The ring of the keyboard focus (T51.4): at least 3 : 1 on the window and the panel in every palette.
    pub focus: Color32,
    /// The edge of a field and of a list (T51.4): at least 3 : 1 on the window and the panel (WCAG 1.4.11), unlike `line`, which
    /// only divides.
    pub edge: Color32,
    /// Size of the small captions of the cards, points (larger in the high-contrast palette).
    pub caption_pt: u8,
    /// Colour the waterfall picture is multiplied by (white = as it is).
    pub wf_tint: Color32,
    /// The night palette draws the picture itself in amber: the brightness of each pixel becomes this colour at
    /// that strength (the page does the same, `web/waterfall.js`); `None` leaves the colour map as it is.
    pub wf_amber: Option<Color32>,
    /// Colour of the labels on the waterfall (they stand on a dark backing: white, amber at night).
    pub wf_label: Color32,
    /// True for the dark palette.
    pub dark: bool,
}

impl Theme {
    /// The colour of a group of the scoring (M66, T66.2): the window to call is the colour of a good state, the preparation the colour of a
    /// warning, watching the dimmed text. The colour always goes with the shape [`Group::glyph`] and the word of the group. Each is at
    /// least 4.5 : 1 on the window, the panel and the ground of a control in every palette (the test `the_group_colours_are_readable_in_every_palette`).
    pub const fn group_color(&self, group: cw_lang::sap::Group) -> Color32 {
        match group {
            cw_lang::sap::Group::Window => self.group_window,
            cw_lang::sap::Group::Prepare => self.group_prepare,
            cw_lang::sap::Group::Watch => self.text_dim,
        }
    }

    /// The colour of a station outside the scoring (M66, T66.2): the faint text, with the shape [`cw_lang::sap::OUTSIDE_GLYPH`].
    pub const fn outside_color(&self) -> Color32 {
        self.text_faint
    }

    /// The colour of the sign of a dimmed transmission (B2): `text_dim`, and the full `text` in the palettes that have a colour of their
    /// own for the dimmed text (the contrast and the night one), where the sign is the second carrier of the dimming.
    pub const fn dim_mark(&self) -> Color32 {
        if self.text_dimmed.r() == self.text_faint.r()
            && self.text_dimmed.g() == self.text_faint.g()
            && self.text_dimmed.b() == self.text_faint.b()
        {
            self.text_dim
        } else {
            self.text
        }
    }

    /// The palette for a text on a stripe of a table (`bg_widget`): the grounds of the callsigns are moved towards their letters, because the usual ones
    /// cannot be told from the stripe.
    pub fn on_stripe(&self) -> Theme {
        /// How far, as a part of the way to the colour of the letters: with it each ground differs from the stripe at least as much as the
        /// usual one does from a plain row.
        const TOWARDS_TEXT: f32 = 0.11;
        Theme {
            call_bg: self.call_bg.lerp_to_gamma(self.call, TOWARDS_TEXT),
            mycall_bg: self.mycall_bg.lerp_to_gamma(self.mycall_fg, TOWARDS_TEXT),
            ..*self
        }
    }

    /// The dark palette.
    pub const fn dark() -> Theme {
        Theme {
            bg_window: hex(0x0E131A),
            bg_panel: hex(0x161E28),
            bg_widget: hex(0x222E3C),
            line: hex(0x304052),
            text: hex(0xE8EFF6),
            text_dim: hex(0x9CACC0),
            text_faint: hex(0x9CACC0),
            text_dimmed: hex(0x9CACC0),
            call: hex(0x60CAFF),
            call_bg: hex(0x1B3446),
            mycall_fg: hex(0xFFD479),
            mycall_bg: hex(0x4A3305),
            proc_word: hex(0xAB84E4),
            alt: hex(0xD2A8FF),
            ok: hex(0x3FB950),
            warn: hex(0xF0883E),
            group_window: hex(0x3FB950),
            group_prepare: hex(0xF0883E),
            zone_warn: hex(0xF0883E),
            error: hex(0xF85149),
            rec: hex(0xDA3633),
            focus: hex(0x89D8FF),
            edge: hex(0x5A6E85),
            caption_pt: 12,
            wf_tint: Color32::WHITE,
            wf_amber: None,
            wf_label: Color32::WHITE,
            dark: true,
        }
    }

    /// The light palette.
    pub const fn light() -> Theme {
        Theme {
            bg_window: hex(0xF7F9FC),
            bg_panel: hex(0xFFFFFF),
            bg_widget: hex(0xE8EEF5),
            line: hex(0xCDD7E2),
            text: hex(0x162332),
            text_dim: hex(0x526579),
            text_faint: hex(0x526579),
            text_dimmed: hex(0x526579),
            call: hex(0x005A95),
            call_bg: hex(0xE3EEF8),
            mycall_fg: hex(0x794600),
            mycall_bg: hex(0xFFE7A8),
            proc_word: hex(0x7B20DE),
            alt: hex(0x8250DF),
            ok: hex(0x1A7F37),
            warn: hex(0xBC4C00),
            group_window: hex(0x17712F),
            group_prepare: hex(0xA84300),
            zone_warn: hex(0xBC4C00),
            error: hex(0xCF222E),
            rec: hex(0xCF222E),
            focus: hex(0x0056B3),
            edge: hex(0x74869C),
            caption_pt: 12,
            wf_tint: Color32::WHITE,
            wf_amber: None,
            wf_label: Color32::WHITE,
            dark: false,
        }
    }

    /// The high-contrast palette: black ground, white text, strong colours.
    pub const fn contrast() -> Theme {
        Theme {
            bg_window: hex(0x000000),
            bg_panel: hex(0x000000),
            bg_widget: hex(0x1C1C1C),
            line: hex(0xA0A0A0),
            text: hex(0xFFFFFF),
            text_dim: hex(0xF2F2F2),
            text_faint: hex(0xE6E6E6),
            text_dimmed: hex(0x999999),
            call: hex(0x5CE1FF),
            call_bg: hex(0x08293A),
            mycall_fg: hex(0xFFFF4D),
            mycall_bg: hex(0x3D3300),
            proc_word: hex(0xC08CFF),
            alt: hex(0xE9B8FF),
            ok: hex(0x5CFF7A),
            warn: hex(0xFFB020),
            group_window: hex(0x5CFF7A),
            group_prepare: hex(0xFFB020),
            zone_warn: hex(0xFFB020),
            error: hex(0xFF6B63),
            rec: hex(0xFF3B30),
            focus: hex(0x5CE1FF),
            edge: hex(0xA0A0A0),
            caption_pt: 13,
            wf_tint: Color32::WHITE,
            wf_amber: None,
            wf_label: Color32::WHITE,
            dark: true,
        }
    }

    /// The night palette: warm and dim, every text and the chrome at a low luminance together.
    /// The text is brighter than the dimmed words, the callsigns brighter still, so the roles stay
    /// apart without blue or white light.
    pub const fn night() -> Theme {
        Theme {
            bg_window: hex(0x090705),
            bg_panel: hex(0x120D09),
            bg_widget: hex(0x1E1610),
            line: hex(0x3A2C20),
            text: hex(0xCC9560),
            text_dim: hex(0xAA7D4E),
            text_faint: hex(0xA47848),
            text_dimmed: hex(0x9C724A),
            call: hex(0xDCA250),
            call_bg: hex(0x241A0C),
            mycall_fg: hex(0xF0C060),
            mycall_bg: hex(0x3A2806),
            proc_word: hex(0x9F7B89),
            alt: hex(0xC28FA8),
            ok: hex(0x8DAE5A),
            warn: hex(0xD98A3A),
            group_window: hex(0x8DAE5A),
            // darker than the callsign (0xDCA250): the two were nearly one colour
            group_prepare: hex(0xC4682A),
            zone_warn: hex(0xFF6B4A),
            error: hex(0xF08C6A),
            rec: hex(0xD0604A),
            focus: hex(0xDCA250),
            edge: hex(0x7A5F44),
            caption_pt: 12,
            wf_tint: Color32::WHITE,
            wf_amber: Some(hex(0xD08C50)),
            wf_label: hex(0xE0A872),
            dark: true,
        }
    }

    /// The colour of a number that was read in one transmission only (T67.45). At night the warning colour is as amber as the text, so it is a darker red
    /// there, which people who do not tell red from green see too (`docs/results/t6745/colours.py`).
    pub const fn by_ear(&self) -> Color32 {
        if self.wf_amber.is_some() {
            hex(0xDA5518)
        } else {
            self.warn
        }
    }

    /// The same palette with the state colours of the Okabe-Ito set: good is blue, a warning is
    /// orange, an error is vermilion, so that they stay apart without telling red from green.
    pub const fn safe(mut self) -> Theme {
        if self.dark {
            self.ok = hex(0x56B4E9);
            self.warn = hex(0xE69F00);
            self.group_window = hex(0x56B4E9);
            self.group_prepare = hex(0xE69F00);
            self.zone_warn = if self.wf_amber.is_some() {
                hex(0xFF8F5E)
            } else {
                hex(0xE69F00)
            };
            self.error = hex(0xFF8F5E);
            self.rec = hex(0xD55E00);
        } else {
            self.ok = hex(0x0072B2);
            self.warn = hex(0x9A6700);
            self.group_window = hex(0x0B69A3);
            self.group_prepare = hex(0x8A5A00);
            self.zone_warn = hex(0x9A6700);
            self.error = hex(0xB34700);
            self.rec = hex(0xB34700);
        }
        self
    }

    /// The palette for a choice; `system_dark` is what the OS reports (`None` = unknown = dark).
    pub fn resolve(choice: ThemeChoice, system_dark: Option<bool>) -> Theme {
        match choice {
            ThemeChoice::Dark => Theme::dark(),
            ThemeChoice::Light => Theme::light(),
            ThemeChoice::Contrast => Theme::contrast(),
            ThemeChoice::Night => Theme::night(),
            ThemeChoice::System => {
                if system_dark.unwrap_or(true) {
                    Theme::dark()
                } else {
                    Theme::light()
                }
            }
        }
    }

    /// Strength (0..=255) of the call colour in the fill of a selection. The night palette takes a weaker one: its text is
    /// dim, and the text on a selection must still reach 4.5:1 (T23.1).
    pub fn selection_alpha(&self) -> u8 {
        if self.wf_amber.is_some() {
            50
        } else {
            80
        }
    }

    /// The `egui` visuals of this palette.
    pub fn visuals(&self) -> egui::Visuals {
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.panel_fill = self.bg_panel;
        v.window_fill = self.bg_panel;
        v.extreme_bg_color = self.bg_window;
        v.faint_bg_color = self.bg_widget;
        v.code_bg_color = self.bg_widget;
        v.window_stroke = egui::Stroke::new(1.0, self.line);
        v.hyperlink_color = self.call;
        v.warn_fg_color = self.warn;
        v.error_fg_color = self.error;
        v.weak_text_color = Some(self.text_dim);
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(
            self.call.r(),
            self.call.g(),
            self.call.b(),
            self.selection_alpha(),
        );
        // the outline of a selected button is the text colour (T23.1): the callsign colour is not a text role (and egui writes the
        // text of a selected button and of a selected text with this colour)
        v.selection.stroke = egui::Stroke::new(1.0, self.text);
        let radius = egui::CornerRadius::same(WIDGET_RADIUS);
        v.window_corner_radius = radius;
        v.menu_corner_radius = radius;
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.bg_panel;
        w.noninteractive.weak_bg_fill = self.bg_panel;
        w.noninteractive.bg_stroke = egui::Stroke::new(1.0, self.line);
        w.noninteractive.fg_stroke = egui::Stroke::new(1.0, self.text_dim);
        for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            s.corner_radius = radius;
            s.fg_stroke.color = self.text;
        }
        w.noninteractive.corner_radius = radius;
        w.inactive.bg_fill = self.bg_widget;
        w.inactive.weak_bg_fill = self.bg_widget;
        // the edge of a field and of a button outside the bar: 3 : 1 on the panel (WCAG 1.4.11); the bar and the buttons of the text
        // have none of their own (`calm_controls`)
        w.inactive.bg_stroke = egui::Stroke::new(1.0, self.edge);
        w.hovered.weak_bg_fill = mix(self.bg_widget, self.call, 0.18);
        w.hovered.bg_fill = w.hovered.weak_bg_fill;
        w.hovered.bg_stroke = egui::Stroke::new(1.0, self.call);
        w.active.weak_bg_fill = mix(self.bg_widget, self.call, 0.35);
        w.active.bg_fill = w.active.weak_bg_fill;
        // egui draws a widget that has the keyboard focus (and a pressed one) with these visuals: so the ring of the focus is this
        // stroke, 2 points in the colour of the focus (T51.4)
        w.active.bg_stroke = egui::Stroke::new(2.0, self.focus);
        w.open.weak_bg_fill = self.bg_widget;
        w.open.bg_fill = self.bg_widget;
        v
    }

    /// The style of the controls of the calm look (T51.4): the controls of the bar and of the actions of the text have a fill and no
    /// frame (the fill and the label carry them), the hover and the active state keep the edge in the callsign colour. Apply it inside
    /// the `ui` of the bar and of the toolbars only.
    pub fn calm_controls(ui: &mut egui::Ui) {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.bg_stroke = egui::Stroke::NONE;
    }

    /// The style of the actions of the text (Clear, Copy, Download), T51.4: no frame and no fill at rest, the label in the dim text
    /// colour; the fill shows with the pointer and the focus (the page's `.toolbar button`). Apply inside the `ui` of the row.
    pub fn quiet_actions(ui: &mut egui::Ui) {
        let dim = ui.visuals().widgets.noninteractive.fg_stroke.color;
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.bg_stroke = egui::Stroke::NONE;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.fg_stroke.color = dim;
    }

    /// Sets visuals (both palettes, so a change of the operating system's theme works), the
    /// theme preference and the spacing.
    pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
        Theme::apply_with(ctx, choice, false);
    }

    /// Like [`Theme::apply`] with the colour-blind-safe state colours switched on or off.
    pub fn apply_with(ctx: &egui::Context, choice: ThemeChoice, safe: bool) {
        let tune = |t: Theme| if safe { t.safe() } else { t };
        // the dark visuals carry the palette of the choice: the night palette (amber on a very dark ground) too
        let dark = match choice {
            ThemeChoice::Contrast => Theme::contrast(),
            ThemeChoice::Night => Theme::night(),
            _ => Theme::dark(),
        };
        ctx.set_visuals_of(egui::Theme::Dark, tune(dark).visuals());
        ctx.set_visuals_of(egui::Theme::Light, tune(Theme::light()).visuals());
        ctx.set_theme(choice.preference());
        ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(ITEM_SPACING.0, ITEM_SPACING.1);
            s.spacing.window_margin = egui::Margin::same(PANEL_MARGIN);
            s.spacing.button_padding = egui::vec2(8.0, 4.0);
            s.spacing.interact_size.y = CONTROL_HEIGHT;
            s.animation_time = TRANSITION_S;
            for (style, size) in [
                (egui::TextStyle::Body, BODY_PT),
                (egui::TextStyle::Button, BODY_PT),
                (egui::TextStyle::Monospace, BODY_PT),
                (egui::TextStyle::Small, 12.0),
            ] {
                if let Some(f) = s.text_styles.get_mut(&style) {
                    f.size = size;
                }
            }
        });
    }

    /// The palette in use now.
    pub fn current(ctx: &egui::Context, choice: ThemeChoice) -> Theme {
        let system_dark = ctx.system_theme().map(|t| t == egui::Theme::Dark);
        Theme::resolve(choice, system_dark)
    }

    /// The palette in use now, with the colour-blind-safe state colours when asked.
    pub fn current_with(ctx: &egui::Context, choice: ThemeChoice, safe: bool) -> Theme {
        let t = Theme::current(ctx, choice);
        if safe {
            t.safe()
        } else {
            t
        }
    }
}

/// The frame of the top bar: 16 points at the sides (the margin of the content), room above and below for the 48 points of the bar.
pub fn bar_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::side_top_panel(style).inner_margin(egui::Margin::symmetric(CONTENT_MARGIN, 4))
}

/// The frame of the footer: one ground, the margin of the content at the sides.
pub fn footer_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::side_top_panel(style).inner_margin(egui::Margin::symmetric(CONTENT_MARGIN, 6))
}

/// The frame of the central panel (the text and its actions): 16 points at the sides, 6 above (the row of actions stands on the line of the
/// heading of the first card, V4), 12 below.
pub fn central_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::central_panel(style).inner_margin(egui::Margin {
        left: CONTENT_MARGIN,
        right: CONTENT_MARGIN,
        top: 6,
        bottom: 12,
    })
}

/// The frame of the side panel (the cards): 12 points all round, so that the cards stand on the grid.
pub fn side_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::side_top_panel(style).inner_margin(egui::Margin::same(12))
}

/// Draws the ring of the keyboard focus round a widget that has none of its own (a button without a frame, a clickable label): every
/// Tab stop shows where it is, as the page's outline does (L8-e4).
pub fn focus_ring(ui: &egui::Ui, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect.expand(2.0),
            3.0,
            egui::Stroke::new(2.0, ui.visuals().widgets.active.bg_stroke.color),
            egui::StrokeKind::Outside,
        );
    }
}

/// The height of the fade at the foot of a scrolling panel, points (U16).
pub const SCROLL_FADE_PT: f32 = 14.0;

/// The room a scroll bar drawn at rest takes beside the content, points: the bar itself (6) and 4 of air before it, so that input
/// fields do not touch it (U17).
pub const BAR_ROOM_PT: f32 = 10.0;

/// The thin scroll bar that is drawn at rest (egui 0.37's default floating bar is transparent until the pointer comes, so
/// `ScrollBarVisibility::AlwaysVisible` alone shows nothing), with [`BAR_ROOM_PT`] beside the content, and no fade of egui's own.
pub fn bar_at_rest_style() -> egui::style::ScrollStyle {
    let mut s = egui::style::ScrollStyle {
        floating_allocated_width: BAR_ROOM_PT,
        ..egui::style::ScrollStyle::thin()
    };
    s.fade.strength = 0.0;
    s
}

/// Switches egui's own fade (top and bottom, 20 points, strength 0.5) off in the scroll areas of this `ui`, where
/// [`paint_scroll_fade`] draws the only one, at the foot, as the page does (U16).
pub fn own_fade_only(ui: &mut egui::Ui) {
    ui.spacing_mut().scroll.fade.strength = 0.0;
}

/// True when a scroll area has more content below what it shows (U16): the fade at its foot says so, and only then, so that the
/// last row is never faded once the end is reached.
pub fn scroll_more_below(offset_y: f32, viewport_h: f32, content_h: f32) -> bool {
    content_h - (offset_y + viewport_h) > 1.0
}

/// Fades the foot of a scrolling panel into `fill` (the colour the panel stands on) while there is more below, so that a cut last row
/// reads as "continues" and not as a mistake (U16; the page does the same with a mask on the scrolling body).
pub fn paint_scroll_fade<R>(
    ui: &egui::Ui,
    out: &egui::containers::scroll_area::ScrollAreaOutput<R>,
    fill: Color32,
) {
    if !scroll_more_below(
        out.state.clamped_offset().y,
        out.inner_rect.height(),
        out.content_size.y,
    ) {
        return;
    }
    let h = SCROLL_FADE_PT.min(out.inner_rect.height());
    let top = egui::Rect::from_min_max(
        egui::pos2(out.inner_rect.left(), out.inner_rect.bottom() - h),
        out.inner_rect.right_bottom(),
    );
    let mut mesh = egui::Mesh::default();
    let clear = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 0);
    mesh.colored_vertex(top.left_top(), clear);
    mesh.colored_vertex(top.right_top(), clear);
    mesh.colored_vertex(top.right_bottom(), fill);
    mesh.colored_vertex(top.left_bottom(), fill);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// `a` moved towards `b` by `t` (0..=1), per channel.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// WCAG contrast ratio of two opaque colours (1.0 to 21.0).
#[cfg(test)]
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let lum = |c: Color32| {
        let f = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_header_with_the_keyboard_focus_shows_the_ring() {
        // item 8 of the short round after loop 8: a section header is a Tab stop and shows where the focus is
        let ctx = egui::Context::default();
        let head = std::cell::Cell::new(None::<egui::Id>);
        let frame = |ctx: &egui::Context| -> usize {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let h = egui::CollapsingHeader::new("Znaki")
                        .default_open(true)
                        .show(ui, |_| {});
                    head.set(Some(h.header_response.id));
                    focus_ring(ui, &h.header_response);
                },
            );
            let mut out = out;
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter(|cs| matches!(&cs.shape, egui::Shape::Rect(r) if r.stroke.width == 2.0))
                .count()
        };
        let unfocused = frame(&ctx);
        let id = head.get().expect("the header was drawn");
        ctx.memory_mut(|m| m.request_focus(id));
        let focused = frame(&ctx);
        assert!(
            focused > unfocused,
            "the focused header shows a ring: {unfocused} -> {focused}"
        );
    }

    #[test]
    fn contrast_of_black_and_white_is_21() {
        assert!((contrast_ratio(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn text_is_readable_on_panels_in_both_palettes() {
        for t in [Theme::dark(), Theme::light()] {
            assert!(contrast_ratio(t.text, t.bg_panel) >= 7.0, "{}", t.dark);
            assert!(contrast_ratio(t.text_dim, t.bg_panel) >= 4.5, "{}", t.dark);
        }
    }

    #[test]
    fn the_words_of_no_interest_are_readable_on_white_and_the_contrast_captions_are_bright() {
        let l = Theme::light();
        // 2026-12-12 (U10): the procedure words are lighter than the text so that they differ from it (2.5 : 1); 6.4 : 1 on white
        assert!(contrast_ratio(l.proc_word, l.bg_panel) >= 4.5);
        assert!(contrast_ratio(l.proc_word, l.bg_window) >= 4.5);
        assert!(contrast_ratio(l.proc_word, l.text) >= 2.0);
        // the light words are far from white (6.4 : 1), not merely readable; the night ones are seen against the night text
        assert!(contrast_ratio(l.proc_word, l.bg_panel) >= 6.0);
        let n = Theme::night();
        assert!(contrast_ratio(n.proc_word, n.text) >= 1.4); // 1.51
        let c = Theme::contrast();
        // the grey of the captions is as bright as the text in the contrast palette, and larger
        assert!(contrast_ratio(c.text_dim, c.bg_panel) >= 15.0);
        assert!(contrast_ratio(c.text_faint, c.bg_panel) >= 13.0);
        assert!(c.caption_pt > Theme::dark().caption_pt);
    }

    #[test]
    fn every_text_role_is_readable() {
        // T23.1: every text role reaches its contrast on the panel, the callsign ground and the selection
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let name = format!("dark={}", t.dark);
            assert!(contrast_ratio(t.text, t.bg_panel) >= 7.0, "text {name}");
            for (role, c) in [
                ("text_dim", t.text_dim),
                ("text_faint", t.text_faint),
                ("call", t.call),
                ("proc_word", t.proc_word),
                ("alt", t.alt),
                ("ok", t.ok),
                ("warn", t.warn),
                ("error", t.error),
                ("mycall_fg", t.mycall_fg),
            ] {
                assert!(
                    contrast_ratio(c, t.bg_panel) >= 4.5,
                    "{role} on panel, {name}"
                );
            }
            assert!(
                contrast_ratio(t.mycall_fg, t.mycall_bg) >= 4.5,
                "own call, {name}"
            );
            for (role, c) in [("call", t.call), ("text_dim", t.text_dim)] {
                assert!(
                    contrast_ratio(c, t.call_bg) >= 4.5,
                    "{role} on call ground, {name}"
                );
            }
            let selection = mix(t.bg_panel, t.call, f32::from(t.selection_alpha()) / 255.0);
            assert!(
                contrast_ratio(t.text, selection) >= 4.5,
                "text on selection, {name}"
            );
        }
    }

    /// The `--name: #hex;` declarations of the block that starts with `head` in `css`.
    fn css_block(css: &str, head: &str) -> Vec<(String, (u8, u8, u8))> {
        let start = css
            .find(head)
            .unwrap_or_else(|| panic!("block {head} in style.css"));
        let body = &css[start + head.len()..];
        let body = &body[..body.find('}').expect("end of the block")];
        body.split(';')
            .filter_map(|decl| {
                let (name, value) = decl.split_once(':')?;
                let name = name.trim().strip_prefix("--")?;
                let hex_part = value.trim().strip_prefix('#')?;
                if hex_part.len() != 6 {
                    return None;
                }
                let v = u32::from_str_radix(hex_part, 16).ok()?;
                Some((name.to_string(), ((v >> 16) as u8, (v >> 8) as u8, v as u8)))
            })
            .collect()
    }

    #[test]
    fn the_page_colours_are_the_colours_of_the_program() {
        // T23.1: the palettes of web/style.css are the palettes of theme.rs, role by role, in every block that sets them
        let css = include_str!("../../../web/style.css");
        let rgb = |c: Color32| (c.r(), c.g(), c.b());
        let roles = |t: Theme| -> Vec<(&'static str, Color32)> {
            vec![
                ("bg-window", t.bg_window),
                ("bg-panel", t.bg_panel),
                ("bg-widget", t.bg_widget),
                ("line", t.line),
                ("text", t.text),
                ("text-dim", t.text_dim),
                ("text-faint", t.text_faint),
                ("text-dimmed", t.text_dimmed),
                ("call", t.call),
                ("call-bg", t.call_bg),
                ("mycall-fg", t.mycall_fg),
                ("mycall-bg", t.mycall_bg),
                ("proc", t.proc_word),
                ("alt", t.alt),
                ("ok", t.ok),
                ("warn", t.warn),
                ("group-window", t.group_window),
                ("group-prepare", t.group_prepare),
                ("error", t.error),
                ("rec", t.rec),
                ("focus", t.focus),
                ("edge", t.edge),
            ]
        };
        let blocks: [(&str, Theme); 5] = [
            (":root {", Theme::dark()),
            (":root[data-theme=\"light\"] {", Theme::light()),
            (":root[data-theme=\"contrast\"] {", Theme::contrast()),
            (":root[data-theme=\"night\"] {", Theme::night()),
            ("  :root[data-theme=\"system\"] {", Theme::light()),
        ];
        for (head, theme) in blocks {
            let decls = css_block(css, head);
            for (name, expect) in roles(theme) {
                let got = decls.iter().find(|(n, _)| n == name);
                let got = got.unwrap_or_else(|| panic!("{head}: --{name} is missing"));
                assert_eq!(got.1, rgb(expect), "{head}: --{name}");
            }
        }
        // the colour-blind-safe state colours (the safe blocks of the page), dark and light
        for (head, base) in [
            (":root[data-safe=\"1\"] {", Theme::dark()),
            (
                ":root[data-safe=\"1\"][data-theme=\"light\"] {",
                Theme::light(),
            ),
        ] {
            let decls = css_block(css, head);
            let safe = base.safe();
            for (name, expect) in [
                ("ok", safe.ok),
                ("warn", safe.warn),
                ("group-window", safe.group_window),
                ("group-prepare", safe.group_prepare),
                ("error", safe.error),
                ("rec", safe.rec),
            ] {
                let got = decls.iter().find(|(n, _)| n == name);
                let got = got.unwrap_or_else(|| panic!("{head}: --{name} is missing"));
                assert_eq!(got.1, rgb(expect), "{head}: --{name}");
            }
        }
    }

    #[test]
    fn the_group_colours_are_readable_in_every_palette() {
        // T66.2: the four colours of the groups (window, prepare, watch, outside the scoring) are text colours: 4.5 : 1 on the window,
        // the panel and the ground of a control, in the four palettes and in the colour-blind-safe variants of the dark and the light one
        use cw_lang::sap::Group;
        let palettes = [
            ("dark", Theme::dark()),
            ("light", Theme::light()),
            ("contrast", Theme::contrast()),
            ("night", Theme::night()),
            ("dark safe", Theme::dark().safe()),
            ("light safe", Theme::light().safe()),
        ];
        for (name, t) in palettes {
            let colours = [
                ("window", t.group_color(Group::Window)),
                ("prepare", t.group_color(Group::Prepare)),
                ("watch", t.group_color(Group::Watch)),
                ("outside", t.outside_color()),
            ];
            for (group, c) in colours {
                for (ground_name, ground) in [
                    ("window", t.bg_window),
                    ("panel", t.bg_panel),
                    ("widget", t.bg_widget),
                ] {
                    assert!(
                        contrast_ratio(c, ground) >= 4.5,
                        "{group} on {ground_name}, {name}: {:.2}",
                        contrast_ratio(c, ground)
                    );
                }
            }
            // the three groups of the scoring stay apart from each other by more than a shade (shape and word are the other carriers)
            assert_ne!(t.group_color(Group::Window), t.group_color(Group::Prepare));
            assert_ne!(t.group_color(Group::Prepare), t.group_color(Group::Watch));
        }
    }

    #[test]
    fn the_page_names_the_group_colours_as_the_program_does() {
        // T66.2: the tokens `--group-watch` and `--group-outside` of the page are the dim and the faint text, as `Theme::group_color` says (the other two are colours in the blocks of the themes, tied by `the_page_colours_are_the_colours_of_the_program`)
        let css = include_str!("../../../web/style.css");
        for decl in [
            "--group-watch: var(--text-dim);",
            "--group-outside: var(--text-faint);",
            "--touch: 44px;",
        ] {
            assert!(css.contains(decl), "{decl}");
        }
    }

    #[test]
    fn the_focus_ring_and_the_edge_of_a_field_reach_three_to_one_and_the_text_reaches_aa_on_both_grounds(
    ) {
        // T51.4 (WCAG 2.2 AA, 1.4.11 and 1.4.3): the ring and the edge are 3 : 1 on the window and on the panel; every role of text
        // is 4.5 : 1 on the window too (the page draws the text on it), not only on the panel; the same pairs are checked on the page's
        // tokens by tools/web/test-contrast.mjs
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let name = format!("dark={} amber={}", t.dark, t.wf_amber.is_some());
            for ground in [t.bg_window, t.bg_panel] {
                assert!(contrast_ratio(t.focus, ground) >= 3.0, "focus, {name}");
                assert!(contrast_ratio(t.edge, ground) >= 3.0, "edge, {name}");
                for (role, c) in [
                    ("text", t.text),
                    ("text_dim", t.text_dim),
                    ("text_faint", t.text_faint),
                    ("text_dimmed", t.text_dimmed),
                    ("call", t.call),
                    ("proc_word", t.proc_word),
                    ("alt", t.alt),
                    ("ok", t.ok),
                    ("warn", t.warn),
                    ("error", t.error),
                    ("mycall_fg", t.mycall_fg),
                ] {
                    assert!(contrast_ratio(c, ground) >= 4.5, "{role}, {name}");
                }
            }
            // Start: the colour of the window on the callsign colour
            assert!(contrast_ratio(t.bg_window, t.call) >= 4.5, "Start, {name}");
        }
    }

    #[test]
    fn the_calm_palette_is_the_plans_table_and_the_grid_is_the_plans_grid() {
        // visual plan section 2, dark and light
        assert_eq!(Theme::dark().bg_window, hex(0x0E131A));
        assert_eq!(Theme::dark().call, hex(0x60CAFF));
        assert_eq!(Theme::light().mycall_fg, hex(0x794600));
        assert_eq!(Theme::light().focus, hex(0x0056B3));
        assert_eq!(GRID, [4.0, 8.0, 12.0, 16.0, 24.0]);
        assert!(Theme::dark().caption_pt == 12 && Theme::contrast().caption_pt == 13);
    }

    #[test]
    fn the_high_contrast_palette_is_strongly_readable() {
        let t = Theme::contrast();
        for (name, c) in [
            ("text", t.text),
            ("dim", t.text_dim),
            ("faint", t.text_faint),
            ("call", t.call),
            ("ok", t.ok),
            ("warn", t.warn),
            ("error", t.error),
            ("proc", t.proc_word),
            ("alt", t.alt),
            ("line", t.line),
        ] {
            let min = if name == "line" { 3.0 } else { 7.0 };
            assert!(contrast_ratio(c, t.bg_panel) >= min, "{name}");
        }
        assert!(contrast_ratio(t.mycall_fg, t.mycall_bg) >= 7.0);
        assert!(contrast_ratio(t.text, t.bg_widget) >= 7.0);
    }

    /// T67.50a, a5: on a stripe of a table the ground of a callsign differs from the row at least as much as the usual ground does from a plain row.
    #[test]
    fn the_grounds_of_the_callsigns_are_seen_on_a_stripe() {
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let on = t.on_stripe();
            for (ink, usual, ground) in [
                (t.call, t.call_bg, on.call_bg),
                (t.mycall_fg, t.mycall_bg, on.mycall_bg),
            ] {
                let plain = contrast_ratio(usual, t.bg_panel);
                let stripe = contrast_ratio(ground, t.bg_widget);
                assert!(stripe >= plain, "{stripe:.3} < {plain:.3}, {ground:?}");
                assert!(contrast_ratio(ink, ground) >= 4.5, "{ground:?}");
            }
        }
    }

    #[test]
    fn the_safe_colours_keep_good_warning_and_error_apart_and_readable() {
        for base in [Theme::dark(), Theme::light(), Theme::contrast()] {
            let t = base.safe();
            for (name, c) in [("ok", t.ok), ("warn", t.warn), ("error", t.error)] {
                assert!(contrast_ratio(c, t.bg_panel) >= 3.0, "{name} on {}", t.dark);
            }
            // good lies on the blue side, warning and error on the orange side: the blue-orange
            // axis survives the common kinds of colour vision deficiency (red-green does not)
            assert!(t.ok.b() > t.ok.r(), "good is blue");
            assert!(t.warn.r() > t.warn.b() && t.error.r() > t.error.b());
            assert!(
                t.ok != base.ok && t.warn != t.error,
                "no usual red-green pair"
            );
        }
    }

    #[test]
    fn palette_follows_the_choice() {
        assert!(Theme::resolve(ThemeChoice::Dark, Some(false)).dark);
        assert!(!Theme::resolve(ThemeChoice::Light, Some(true)).dark);
        assert!(!Theme::resolve(ThemeChoice::System, Some(false)).dark);
        assert!(Theme::resolve(ThemeChoice::System, None).dark);
        for c in [
            ThemeChoice::Dark,
            ThemeChoice::Light,
            ThemeChoice::System,
            ThemeChoice::Contrast,
        ] {
            assert_eq!(ThemeChoice::parse(c.as_str()), c);
        }
        assert!(Theme::resolve(ThemeChoice::Contrast, Some(false)).dark);
        assert_eq!(ThemeChoice::parse("???"), ThemeChoice::Dark);
    }

    #[test]
    fn the_night_choice_gives_the_night_palette_to_the_window_buttons_and_selection() {
        let ctx = egui::Context::default();
        Theme::apply(&ctx, ThemeChoice::Night);
        let v = ctx.style_of(egui::Theme::Dark).visuals.clone();
        let n = Theme::night();
        assert_eq!(v.panel_fill, n.bg_panel);
        assert_eq!(v.window_fill, n.bg_panel);
        assert_eq!(v.widgets.inactive.weak_bg_fill, n.bg_widget);
        assert_eq!(v.widgets.inactive.fg_stroke.color, n.text);
        // not the blue of the dark palette
        Theme::apply(&ctx, ThemeChoice::Dark);
        let d = ctx.style_of(egui::Theme::Dark).visuals.clone();
        assert_ne!(d.panel_fill, v.panel_fill);
        // luminance of the ground of the night: very low
        let lum = |c: Color32| {
            0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
        };
        assert!(lum(v.panel_fill) < 30.0);
    }

    #[test]
    fn visuals_use_the_palette() {
        let t = Theme::dark();
        let v = t.visuals();
        assert_eq!(v.panel_fill, t.bg_panel);
        assert_eq!(v.selection.bg_fill.a(), Theme::dark().selection_alpha());
        assert!(v.dark_mode);
        assert!(!Theme::light().visuals().dark_mode);
    }

    #[test]
    fn mix_endpoints() {
        let (a, b) = (Color32::from_rgb(0, 0, 0), Color32::from_rgb(200, 100, 50));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
    }

    /// T67.45: the routine words have a hue of their own in every palette, violet, so they are not
    /// taken for an unsure letter (grey) or a callsign (blue). The distances, also without red or green: `docs/results/t6745/colours.py`.
    #[test]
    fn t6745_the_routine_words_are_violet_in_every_palette() {
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let c = t.proc_word;
            assert!(c.r() > c.g() && c.b() > c.g(), "{c:?}");
            assert!(c != t.text_dim && c != t.call && c != t.text);
        }
        let l = Theme::light();
        assert!(contrast_ratio(l.proc_word, l.bg_panel) >= 6.0);
    }

    #[test]
    fn t6745_the_number_to_check_by_ear_is_no_colour_of_the_text_at_night() {
        for t in [Theme::night(), Theme::night().safe()] {
            let c = t.by_ear();
            assert!(contrast_ratio(c, t.bg_panel) >= 4.5 && contrast_ratio(c, t.bg_window) >= 4.5);
            // also without the colours it is darker than a number read twice
            assert!(
                contrast_ratio(t.text, c) >= 1.4,
                "{}",
                contrast_ratio(t.text, c)
            );
        }
        assert_eq!(Theme::dark().by_ear(), Theme::dark().warn);
    }

    #[test]
    fn the_zone_warning_stands_apart_from_the_text_in_every_palette_and_has_no_blue() {
        // L7-P3: at night the text and the warning are both amber, so the mark has its own red-orange hue
        for (name, t) in [
            ("dark", Theme::dark()),
            ("light", Theme::light()),
            ("contrast", Theme::contrast()),
            ("night", Theme::night()),
            ("night safe", Theme::night().safe()),
            ("dark safe", Theme::dark().safe()),
            ("light safe", Theme::light().safe()),
        ] {
            assert!(
                contrast_ratio(t.zone_warn, t.bg_panel) >= 4.5,
                "{name}: the mark is readable"
            );
        }
        let n = Theme::night();
        assert!(n.zone_warn != n.warn && n.zone_warn != n.text && n.zone_warn != n.call);
        assert!(
            n.zone_warn.g() < n.text.g() && n.zone_warn.r() > n.text.r(),
            "redder than the text"
        );
        assert!(n.zone_warn.r() > n.zone_warn.g() && n.zone_warn.g() > n.zone_warn.b());
        assert_eq!(Theme::dark().zone_warn, Theme::dark().warn);
    }

    #[test]
    fn the_night_palette_is_dim_warm_and_still_readable() {
        let n = Theme::night();
        let d = Theme::dark();
        let luma = |c: Color32| {
            0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
        };
        // every text colour and the chrome are much dimmer than in the dark palette
        for (name, a, b) in [
            ("text", n.text, d.text),
            ("dim", n.text_dim, d.text_dim),
            ("call", n.call, d.call),
            ("panel", n.bg_panel, d.bg_panel),
        ] {
            assert!(luma(a) < luma(b) || name == "panel", "{name}");
        }
        assert!(luma(n.text) < 0.7 * luma(d.text));
        // warm: red above green above blue in the text and the callsigns
        for c in [n.text, n.text_dim, n.call] {
            assert!(c.r() > c.g() && c.g() > c.b(), "{c:?}");
        }
        // readable: the same thresholds as the dark palette
        for (name, c) in [
            ("text", n.text),
            ("call", n.call),
            ("ok", n.ok),
            ("warn", n.warn),
        ] {
            assert!(contrast_ratio(c, n.bg_panel) >= 7.0, "{name}");
        }
        for (name, c) in [
            ("dim", n.text_dim),
            ("faint", n.text_faint),
            ("error", n.error),
            ("proc", n.proc_word),
        ] {
            assert!(contrast_ratio(c, n.bg_panel) >= 4.5, "{name}");
        }
        assert!(contrast_ratio(n.mycall_fg, n.mycall_bg) >= 7.0);
        assert_eq!(ThemeChoice::parse("night"), ThemeChoice::Night);
        assert_eq!(ThemeChoice::Night.as_str(), "night");
        assert_eq!(Theme::resolve(ThemeChoice::Night, None), n);
        // the waterfall picture is amber at night, as it is in the other palettes; every label can be read
        assert!(n.wf_amber.is_some() && d.wf_amber.is_none());
        // T39.17: the signal is not the dimmest element: the top of the picture is brighter than the dimmed text, and the
        // tone lines (the error colour) are brighter than the top of the picture
        let top = n.wf_amber.unwrap_or(n.text);
        assert!(
            luma(top) > luma(n.text_dim),
            "the picture's top is above the dim text"
        );
        assert!(
            luma(n.error) > luma(top),
            "the tone lines stand out of the picture"
        );
        assert!(contrast_ratio(n.error, n.bg_panel) >= 4.5);
        for t in [Theme::dark(), Theme::light(), Theme::contrast(), n] {
            assert!(contrast_ratio(t.wf_label, Color32::from_rgb(20, 20, 20)) >= 7.0);
        }
        assert!(
            Theme::light().wf_label == Color32::WHITE,
            "light: white on the dark backing, not the dark text colour"
        );
    }

    #[test]
    fn the_foot_of_a_scrolling_panel_fades_only_while_there_is_more_below() {
        // U16: the fade is a mesh at the foot; at the end of the content (or with nothing to scroll) there is none, so the last
        // row is whole
        assert!(scroll_more_below(0.0, 100.0, 180.0));
        assert!(scroll_more_below(70.0, 100.0, 180.0));
        assert!(!scroll_more_below(80.0, 100.0, 180.0));
        assert!(!scroll_more_below(0.0, 100.0, 90.0));
        let meshes = |rows: usize, offset: f32, fade: bool| {
            let ctx = egui::Context::default();
            let mut count = 0;
            // two frames: the offset given is clamped to the content once its size is known
            for _ in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(200.0, 100.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let area = egui::ScrollArea::vertical()
                            .id_salt("fade")
                            .vertical_scroll_offset(offset)
                            .show(ui, |ui| {
                                for i in 0..rows {
                                    ui.label(format!("row {i}"));
                                }
                            });
                        if fade {
                            paint_scroll_fade(ui, &area, Color32::BLACK);
                        }
                    },
                );
                out.textures_delta.clear();
                count = out
                    .shapes
                    .iter()
                    .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
                    .count();
            }
            count
        };
        // what the fade adds: the meshes with it less the meshes without it
        let added = |rows, offset| meshes(rows, offset, true) - meshes(rows, offset, false);
        assert_eq!(added(2, 0.0), 0, "nothing to scroll");
        assert_eq!(
            added(30, 0.0),
            1,
            "a long list that stands at its top fades"
        );
        assert_eq!(added(30, 10_000.0), 0, "at the end the last row is whole");
    }
}
