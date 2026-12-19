//! The looks of the waterfall (T39.22): the ten looks of the design mockup,
//! with the animation options and the three presets. The default look is `classic` (T39.27; the old `default` id and any
//! unknown id map to it). The page has the same
//! table in `web/waterfall-looks.js`; `tools/web/test-waterfall-looks.mjs` checks that both editions hold the same values.

use std::sync::OnceLock;

/// A colour scale: 256 entries, one per level `0..=255` (level 0 is the dark end, the noise).
pub type Lut = [[u8; 3]; 256];

/// How a look draws the rows: as the picture (`Pixel`) or as one profile line per row (`Ridge`, the mockup's "Grzbiety").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The picture of the history, one colour per cell.
    Pixel,
    /// Each row is drawn as a profile line that rises with the level (the ridge look).
    Ridge,
}

/// One look: the colour stops (evenly spaced from the dark end to the top), the kind, the extras of the mockup.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// The name of the look in the settings and in the page (`classic`, `ice`, ...).
    pub id: &'static str,
    /// The colour stops, dark end first.
    pub stops: &'static [[u8; 3]],
    /// Pixel picture or ridge lines.
    pub kind: Kind,
    /// Scanlines and a vignette over the picture (the two CRT looks).
    pub crt: bool,
    /// A light look: dark ink on a light ground, so the labels are dark on a light backing.
    pub light: bool,
}

/// All looks: `classic` first (the default look, T39.27), then the other nine of the mockup in its order.
pub const LOOKS: [Look; 10] = [
    Look {
        id: "classic",
        stops: &[
            [0x02, 0x03, 0x0f],
            [0x0a, 0x1a, 0x6e],
            [0x1e, 0x6f, 0xd0],
            [0x20, 0xc9, 0xe0],
            [0xf2, 0xe4, 0x6b],
            [0xff, 0xb3, 0x47],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "ice",
        stops: &[
            [0x04, 0x0a, 0x16],
            [0x0b, 0x2a, 0x55],
            [0x1c, 0x6a, 0xa8],
            [0x5e, 0xc8, 0xe8],
            [0xd6, 0xf4, 0xff],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "magma",
        stops: &[
            [0x05, 0x00, 0x0a],
            [0x3b, 0x0f, 0x70],
            [0x8c, 0x29, 0x81],
            [0xde, 0x49, 0x68],
            [0xfe, 0x9f, 0x6d],
            [0xff, 0xd9, 0xa8],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "neon",
        stops: &[
            [0x07, 0x03, 0x1a],
            [0x2b, 0x0a, 0x5e],
            [0xb0, 0x17, 0x9c],
            [0xff, 0x3d, 0x9a],
            [0x3d, 0xf2, 0xff],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "amber",
        stops: &[
            [0x0a, 0x06, 0x00],
            [0x3d, 0x22, 0x00],
            [0xa3, 0x5c, 0x00],
            [0xff, 0xb0, 0x00],
            [0xff, 0xe3, 0xa3],
        ],
        kind: Kind::Pixel,
        crt: true,
        light: false,
    },
    Look {
        id: "phosphor",
        stops: &[
            [0x00, 0x0a, 0x02],
            [0x00, 0x3d, 0x12],
            [0x0a, 0x9a, 0x3a],
            [0x39, 0xff, 0x7a],
            [0xd6, 0xff, 0xe3],
        ],
        kind: Kind::Pixel,
        crt: true,
        light: false,
    },
    Look {
        id: "viridis",
        stops: &[
            [0x44, 0x01, 0x54],
            [0x3b, 0x52, 0x8b],
            [0x21, 0x91, 0x8c],
            [0x5e, 0xc9, 0x62],
            [0xfd, 0xe7, 0x25],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "aurora",
        stops: &[
            [0x04, 0x10, 0x1a],
            [0x0b, 0x3b, 0x4a],
            [0x12, 0x80, 0x6e],
            [0x3d, 0xdc, 0x97],
            [0xa0, 0x7b, 0xff],
            [0xf0, 0xb8, 0xff],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: false,
    },
    Look {
        id: "paper",
        stops: &[
            [0xf5, 0xf2, 0xea],
            [0xcf, 0xd8, 0xe3],
            [0x6f, 0x9b, 0xd1],
            [0x2a, 0x5f, 0xb0],
            [0x12, 0x23, 0x4a],
        ],
        kind: Kind::Pixel,
        crt: false,
        light: true,
    },
    Look {
        id: "ridges",
        stops: &[
            [0x0b, 0x0f, 0x14],
            [0x1b, 0x3a, 0x52],
            [0x2f, 0x86, 0xb5],
            [0x5d, 0xe0, 0xe6],
            [0xff, 0xd3, 0x7a],
        ],
        kind: Kind::Ridge,
        crt: false,
        light: false,
    },
];

/// The look with this id; an unknown id (and the old `default`) is the default look, `classic`.
pub fn look_of(id: &str) -> &'static Look {
    LOOKS.iter().find(|l| l.id == id).unwrap_or(&LOOKS[0])
}

/// The 256-entry colour scale of the colour stops, evenly spaced (as the mockup's `lut`): level `i / 255` is linear between
/// the two stops around it, rounded to whole bytes.
pub fn lut_of(stops: &[[u8; 3]]) -> Lut {
    let mut out = [[0u8; 3]; 256];
    if stops.len() < 2 {
        for o in out.iter_mut() {
            *o = stops.first().copied().unwrap_or([0, 0, 0]);
        }
        return out;
    }
    let n = (stops.len() - 1) as f32;
    for (i, o) in out.iter_mut().enumerate() {
        let p = i as f32 / 255.0 * n;
        let k = (p.floor() as usize).min(stops.len() - 2);
        let f = p - k as f32;
        for (c, v) in o.iter_mut().enumerate() {
            let a = f32::from(stops[k][c]);
            let b = f32::from(stops[k + 1][c]);
            *v = (a + (b - a) * f).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// The scale of the default look, built once (the picture reads it for every cell).
pub fn default_lut() -> &'static Lut {
    static LUT: OnceLock<Lut> = OnceLock::new();
    LUT.get_or_init(|| lut_of(LOOKS[0].stops))
}

/// Everything the picture is drawn with: the colour scale, the colour the rows fade to, and the fade (`0` none, the
/// mockup's `fade * 0.85` at most).
#[derive(Clone, Debug)]
pub struct Style {
    /// The colour scale of the look.
    pub lut: Lut,
    /// The first colour of the look: the ground (old rows fade towards it).
    pub bg: [u8; 3],
    /// How far the rows at the far end have faded, `0..=0.85`.
    pub fade: f32,
    /// Pixel or ridge look.
    pub kind: Kind,
    /// Scanlines and vignette (CRT look).
    pub crt: bool,
    /// Light look: the labels are dark on a light backing.
    pub light: bool,
}

impl Style {
    /// The style of a look with the fade of the setting (`fade_pct`, 0 to 100 percent of the mockup's fade).
    pub fn of(look_id: &str, fade_pct: u32) -> Style {
        let look = look_of(look_id);
        Style {
            lut: lut_of(look.stops),
            bg: look.stops[0],
            fade: fade_pct.min(100) as f32 / 100.0 * 0.85,
            kind: look.kind,
            crt: look.crt,
            light: look.light,
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Style {
            lut: *default_lut(),
            bg: LOOKS[0].stops[0],
            fade: 0.0,
            kind: LOOKS[0].kind,
            crt: LOOKS[0].crt,
            light: LOOKS[0].light,
        }
    }
}

/// The animation options and the look as the window stores them (the settings hold the same values).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Animation {
    /// Rows slide in between the steps of the engine (`true`), or jump a row at a time.
    pub smooth_scroll: bool,
    /// The picture is smoothed when it is scaled (`true`), or drawn as sharp cells.
    pub smooth_image: bool,
    /// Fade of the old rows, percent.
    pub fade_pct: u32,
    /// A glow around the bright parts.
    pub bloom: bool,
    /// A short flash at the edge where a station keys.
    pub edge_flash: bool,
    /// The labels at the tones (callsign or frequency and speed).
    pub labels: bool,
}

impl Default for Animation {
    /// The look of the window before T39.22: stepped rows, smoothed picture, no fade, no extras, labels on.
    fn default() -> Self {
        Animation {
            smooth_scroll: false,
            smooth_image: true,
            fade_pct: 0,
            bloom: false,
            edge_flash: false,
            labels: true,
        }
    }
}

/// The three ready sets of the animation options (T39.22): calm, lively and the old monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Slow and smooth: a little fade, no glow, no flash.
    Calm,
    /// Smooth, with the glow and the edge flash.
    Live,
    /// A retro monitor: stepped rows, sharp cells, a strong fade and glow; the labels stay on (T39.26).
    Crt,
}

impl Preset {
    /// The animation options of the preset (the look is not changed).
    pub fn animation(self) -> Animation {
        match self {
            Preset::Calm => Animation {
                smooth_scroll: true,
                smooth_image: true,
                fade_pct: 20,
                bloom: false,
                edge_flash: false,
                labels: true,
            },
            Preset::Live => Animation {
                smooth_scroll: true,
                smooth_image: true,
                fade_pct: 50,
                bloom: true,
                edge_flash: true,
                labels: true,
            },
            Preset::Crt => Animation {
                smooth_scroll: false,
                smooth_image: false,
                fade_pct: 80,
                bloom: true,
                edge_flash: false,
                labels: true,
            },
        }
    }
}

/// The text of a look in the texts of the window (`Strings`), by its id.
pub fn look_name(s: &crate::strings::Strings, id: &str) -> &'static str {
    match id {
        "classic" => s.wf_look_classic,
        "ice" => s.wf_look_ice,
        "magma" => s.wf_look_magma,
        "neon" => s.wf_look_neon,
        "amber" => s.wf_look_amber,
        "phosphor" => s.wf_look_phosphor,
        "viridis" => s.wf_look_viridis,
        "aurora" => s.wf_look_aurora,
        "paper" => s.wf_look_paper,
        "ridges" => s.wf_look_ridges,
        _ => s.wf_look_classic,
    }
}

/// The text of a preset in the texts of the window, by the preset.
pub fn preset_name(s: &crate::strings::Strings, p: Preset) -> &'static str {
    match p {
        Preset::Calm => s.wf_preset_calm,
        Preset::Live => s.wf_preset_live,
        Preset::Crt => s.wf_preset_crt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(c: [u8; 3]) -> f32 {
        0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])
    }

    #[test]
    fn the_scale_starts_and_ends_at_its_stops() {
        for look in LOOKS.iter() {
            let lut = lut_of(look.stops);
            assert_eq!(lut[0], look.stops[0], "{}", look.id);
            assert_eq!(
                lut[255],
                *look.stops.last().unwrap_or(&[0, 0, 0]),
                "{}",
                look.id
            );
        }
    }

    #[test]
    fn the_brightness_runs_from_the_dark_end_to_the_top_and_the_top_is_not_white() {
        for look in LOOKS.iter() {
            let lut = lut_of(look.stops);
            // the dark looks get brighter from the noise to the top; the light one (ink on paper) gets darker. The middle
            // is compared too: a hue that changes (Zorza) need not be monotone step by step.
            if look.light {
                assert!(
                    luma(lut[0]) > luma(lut[128]) && luma(lut[128]) > luma(lut[255]),
                    "{}",
                    look.id
                );
                assert!(luma(lut[0]) > 200.0 && luma(lut[255]) < 80.0, "{}", look.id);
            } else {
                assert!(
                    luma(lut[0]) < luma(lut[128]) && luma(lut[128]) < luma(lut[255]),
                    "{}",
                    look.id
                );
                assert_ne!(
                    lut[255],
                    [255, 255, 255],
                    "{} is not white at the top",
                    look.id
                );
                assert!(luma(lut[255]) < 250.0, "{}", look.id);
            }
        }
    }

    #[test]
    fn the_default_look_is_classic_and_the_old_default_id_maps_to_it() {
        assert_eq!(LOOKS[0].id, "classic");
        assert_eq!(
            look_of("default").id,
            "classic",
            "the removed look of the settings"
        );
        assert_eq!(look_of("nope").id, "classic");
        assert_eq!(default_lut(), &lut_of(look_of("classic").stops));
        assert_eq!(Style::default().bg, look_of("classic").stops[0]);
    }

    #[test]
    fn there_are_ten_looks_with_unique_ids() {
        let mut ids: Vec<&str> = LOOKS.iter().map(|l| l.id).collect();
        assert_eq!(ids.len(), 10);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 10);
        assert!(!ids.contains(&"default"));
        assert_eq!(look_of("ridges").kind, Kind::Ridge);
        assert!(look_of("paper").light);
        assert!(look_of("amber").crt && look_of("phosphor").crt);
        assert!(!look_of("classic").crt);
    }

    #[test]
    fn a_look_name_is_given_for_every_id() {
        let s = crate::strings::s();
        for look in LOOKS.iter() {
            assert!(!look_name(s, look.id).is_empty(), "{}", look.id);
        }
        assert_eq!(look_name(s, "unknown"), s.wf_look_classic);
    }

    #[test]
    fn the_presets_hold_the_values_of_the_mockup() {
        let calm = Preset::Calm.animation();
        assert!(calm.smooth_scroll && calm.smooth_image && !calm.bloom && !calm.edge_flash);
        assert_eq!(calm.fade_pct, 20);
        let live = Preset::Live.animation();
        assert!(live.smooth_scroll && live.bloom && live.edge_flash && live.labels);
        assert_eq!(live.fade_pct, 50);
        let crt = Preset::Crt.animation();
        assert!(!crt.smooth_scroll && !crt.smooth_image && crt.bloom && crt.labels);
        assert_eq!(crt.fade_pct, 80);
    }

    #[test]
    fn the_style_fades_to_the_ground_at_most_by_the_mockup_amount() {
        let s = Style::of("classic", 100);
        assert!((s.fade - 0.85).abs() < 1e-6);
        assert_eq!(s.bg, LOOKS[0].stops[0]);
        assert_eq!(Style::of("classic", 0).fade, 0.0);
        assert_eq!(Style::default().lut, *default_lut());
    }
}
