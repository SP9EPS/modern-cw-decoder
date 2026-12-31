#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Modern CW Decoder: the desktop application.

mod about;
mod alert;
mod alert_ui;
mod app;
mod band;
mod band_ui;
mod band_zoom;
mod bardata;
mod bookinfo;
mod callpanel;
mod card_kit;
mod cards;
mod chipslots;
mod compact;
mod cqplace_ui;
mod demo;
mod ears;
mod error_ui;
mod filebar;
mod glyphs;
mod group;
mod home;
mod iq_file;
mod iqbar;
mod iqlisten;
mod iqplay;
mod iqrun;
mod job;
mod learn_ui;
mod listed;
mod lost;
mod magnify;
mod making;
mod models;
mod monitor;
mod mycall_ui;
mod n1mm;
mod n1mm_tune;
mod next_ui;
mod opening;
mod pathpicker;
mod portlist;
mod radar_map_ui;
mod radar_ui;
mod recording;
mod replay_ui;
mod revision;
mod rig;
mod rules;
mod run;
mod rxstate;
mod sdr;
mod sdr_ui;
mod selfcheck;
mod session;
mod session_ui;
mod settings;
mod settings_ui;
mod shortcuts;
mod source;
mod spots_link;
mod state;
mod statusbar;
mod strings;
mod syslang;
mod textpanel;
mod theme;
mod tnc;
mod topbar;
mod transcript;
mod tutorial;
mod waterfall;
mod waterfall_look;
mod waterfall_ui;
mod wavpicker;
mod wf_back;
mod wf_dial;
mod wf_letters_ui;
mod wf_zoom;
mod wide_wf;
mod wide_wf_ui;
mod workspace;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--self-check") {
        // no window; exit code 0 = all checks passed
        std::process::exit(selfcheck::run_from_args(&args));
    }
    let parsed = match demo::parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("cw-app: {e}");
            std::process::exit(2);
        }
    };
    let stored = settings::Settings::load_checked(&settings::settings_path()).0;
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(parsed.size.unwrap_or(if parsed.compact {
            compact::DEFAULT_COMPACT
        } else {
            [1100.0, 700.0]
        }))
        .with_min_inner_size(if parsed.compact {
            [compact::MIN_COMPACT.0, compact::MIN_COMPACT.1]
        } else {
            [settings::MIN_WINDOW.0, settings::MIN_WINDOW.1]
        });
    if compact::starts_on_top(&stored, parsed.is_scene(), parsed.compact) {
        viewport = viewport.with_always_on_top();
    }
    if !parsed.is_scene() {
        if let Some(w) = stored.window.filter(|w| settings::window_usable(*w, None)) {
            viewport = viewport
                .with_position([w[0], w[1]])
                .with_inner_size([w[2], w[3]]);
        }
    }
    let theme_choice = if parsed.is_scene() {
        theme::ThemeChoice::parse(parsed.theme.as_deref().unwrap_or("dark"))
    } else {
        stored.theme_choice()
    };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Modern CW Decoder",
        options,
        Box::new(move |cc| {
            glyphs::install(&cc.egui_ctx);
            theme::Theme::apply(&cc.egui_ctx, theme_choice);
            if parsed.is_scene() {
                match app::CwApp::demo(&parsed) {
                    Ok(a) => Ok(Box::new(a)),
                    Err(e) => Err(e.into()),
                }
            } else {
                Ok(Box::new(app::CwApp::new()))
            }
        }),
    )
}
