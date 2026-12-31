//! The About tab of the settings window: name, version, author, licence, repository and the tutorial button.

use crate::app::CwApp;
use crate::bookinfo::BookReport;
use crate::strings::{fill, s as txt, Strings};

/// The callsign database as the program and the page name it (a proper name, not translated).
pub const SCP_NAME: &str = "Super Check Partial";
/// The address of the callsign database.
pub const SCP_URL: &str = "https://supercheckpartial.com";
/// The domain of the callsign database, written after its name.
pub const SCP_DOMAIN: &str = "supercheckpartial.com";
/// The Reverse Beacon Network, whose data was used: the domain written in the acknowledgements.
pub const RBN_DOMAIN: &str = "reversebeacon.net";
/// The address of the Reverse Beacon Network.
pub const RBN_URL: &str = "https://www.reversebeacon.net";

/// The author as shown.
pub const AUTHOR: &str = "Paweł SP9EPS";
/// The author's page.
pub const AUTHOR_URL: &str = "https://www.qrz.com/db/SP9EPS";
/// The author's e-mail address.
pub const AUTHOR_EMAIL: &str = "sp9eps@interia.pl";
/// The licence file in the repository.
pub const LICENSE_URL: &str = "https://github.com/SP9EPS/modern-cw-decoder/blob/main/LICENSE";
/// The repository.
pub const REPO_URL: &str = "https://github.com/SP9EPS/modern-cw-decoder";
/// Address of the Buy Me a Coffee page; empty for now, and the button is hidden while it is empty.
pub const BUY_ME_A_COFFEE_URL: &str = "";

/// The address of the e-mail link.
pub fn mailto() -> String {
    format!("mailto:{AUTHOR_EMAIL}")
}

/// The line of the callsign database: its name, its domain, then the release of the loaded book, or the note that no
/// book is loaded (`release` counts only when `loaded`). The name is shown as a link, the rest of the line after it.
pub fn scp_line(s: &Strings, release: Option<&str>, loaded: bool) -> String {
    let mut line = format!("{SCP_NAME} ({SCP_DOMAIN})");
    if !loaded {
        line.push_str(s.about_scp_missing);
    } else if let Some(release) = release {
        line.push_str(&fill(s.about_scp_release, &[release]));
    }
    line
}

/// The acknowledgements text split at its `{}` (the link to the Reverse Beacon Network): the part before the link
/// and the part after it. A text without `{}` is all before the link.
pub fn split_at_link(template: &str) -> (&str, &str) {
    template.split_once("{}").unwrap_or((template, ""))
}

/// The text before a link split in two: what can wrap freely and the opening bracket that must stay with the link (`(` or the
/// full-width `（`, U23). A text that does not end with a bracket has no tail.
pub fn split_open_bracket(before: &str) -> (&str, &str) {
    for open in ['(', '（'] {
        if let Some(head) = before.strip_suffix(open) {
            return (head, &before[head.len()..]);
        }
    }
    (before, "")
}

/// True when the Buy Me a Coffee button is shown: only when the address is not empty.
pub fn coffee_visible(url: &str) -> bool {
    !url.trim().is_empty()
}

impl CwApp {
    /// The About tab of the settings window (T39.7): name, version, author, licence, repository, the
    /// tutorial button and, when an address is set, the coffee button. The tutorial closes the settings.
    pub(crate) fn tab_about(&mut self, ui: &mut egui::Ui) {
        ui.heading(fill(txt().about_line, &[env!("CARGO_PKG_VERSION")]));
        ui.add_space(6.0);
        egui::Grid::new("about-grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label(txt().about_author);
                ui.hyperlink_to(AUTHOR, AUTHOR_URL);
                ui.end_row();
                ui.label(txt().about_contact);
                ui.hyperlink_to(AUTHOR_EMAIL, mailto());
                ui.end_row();
                ui.label(txt().about_license);
                ui.hyperlink_to(txt().about_license_link, LICENSE_URL);
                ui.end_row();
                ui.label(txt().about_repo);
                ui.hyperlink_to(REPO_URL, REPO_URL);
                ui.end_row();
                let s = txt();
                let (loaded, release) = match &self.book_report {
                    BookReport::Loaded { release, .. } => (true, release.as_deref()),
                    _ => (false, None),
                };
                ui.label(s.about_scp_label);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let line = scp_line(s, release, loaded);
                    ui.hyperlink_to(SCP_NAME, SCP_URL);
                    ui.label(line.strip_prefix(SCP_NAME).unwrap_or_default());
                });
                ui.end_row();
                ui.label(s.about_data_label);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let (before, after) = split_at_link(s.about_rbn);
                    // the opening bracket stays with the link: the line is broken before it when the two do not fit (U23)
                    let (head, bracket) = split_open_bracket(before);
                    ui.label(head);
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let glued = ui
                        .painter()
                        .layout_no_wrap(
                            format!("{bracket}{RBN_DOMAIN}"),
                            font,
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x;
                    if !bracket.is_empty() && ui.available_rect_before_wrap().width() < glued {
                        ui.end_row();
                    }
                    ui.label(bracket);
                    ui.hyperlink_to(RBN_DOMAIN, RBN_URL);
                    ui.label(after);
                });
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(txt().tut_show_again).clicked() {
                self.settings_open = false;
                self.start_tutorial();
            }
            if coffee_visible(BUY_ME_A_COFFEE_URL) {
                ui.hyperlink_to(txt().about_coffee, BUY_ME_A_COFFEE_URL);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_opening_bracket_before_the_link_is_split_off_in_every_language() {
        use crate::strings::Lang;
        assert_eq!(split_open_bracket("Network ("), ("Network ", "("));
        assert_eq!(split_open_bracket("Network（"), ("Network", "（"));
        assert_eq!(split_open_bracket("Network"), ("Network", ""));
        for lang in Lang::ALL {
            let (before, _) = split_at_link(lang.strings().about_rbn);
            let (head, tail) = split_open_bracket(before);
            assert_eq!(format!("{head}{tail}"), before);
            assert!(!tail.is_empty(), "{lang:?}: the link stands in brackets");
        }
    }

    #[test]
    fn the_coffee_button_is_hidden_while_the_address_is_empty() {
        assert!(!coffee_visible(BUY_ME_A_COFFEE_URL), "the stub is empty");
        assert!(!coffee_visible("  "));
        assert!(coffee_visible("https://example.org/x"));
    }

    #[test]
    fn the_database_line_shows_the_release_of_the_loaded_book() {
        use crate::strings::Lang;
        let en = Lang::En.strings();
        assert_eq!(
            scp_line(en, Some("2026.12.04"), true),
            "Super Check Partial (supercheckpartial.com), release 2026.12.04"
        );
        assert_eq!(
            scp_line(Lang::Pl.strings(), Some("2026.12.04"), true),
            "Super Check Partial (supercheckpartial.com), wydanie 2026.12.04"
        );
    }

    #[test]
    fn the_database_line_has_no_release_when_the_header_has_none() {
        use crate::strings::Lang;
        assert_eq!(
            scp_line(Lang::En.strings(), None, true),
            "Super Check Partial (supercheckpartial.com)"
        );
        assert_eq!(
            scp_line(Lang::Pl.strings(), None, true),
            "Super Check Partial (supercheckpartial.com)"
        );
    }

    #[test]
    fn the_database_line_says_when_no_book_is_loaded_and_ignores_a_release() {
        use crate::strings::Lang;
        assert_eq!(
            scp_line(Lang::En.strings(), None, false),
            "Super Check Partial (supercheckpartial.com), not loaded"
        );
        assert_eq!(
            scp_line(Lang::Pl.strings(), Some("2026.12.04"), false),
            "Super Check Partial (supercheckpartial.com), nie wczytano"
        );
    }

    #[test]
    fn the_acknowledgements_have_one_link_place_in_every_language() {
        use crate::strings::Lang;
        for lang in Lang::ALL {
            let t = lang.strings();
            assert_eq!(t.about_rbn.matches("{}").count(), 1, "{}", lang.code());
            assert_eq!(
                t.about_scp_release.matches("{}").count(),
                1,
                "{}",
                lang.code()
            );
            assert!(
                t.about_rbn.contains("Reverse Beacon Network"),
                "{}",
                lang.code()
            );
            assert!(t.about_scp_missing.len() > 2, "{}", lang.code());
        }
    }

    #[test]
    fn the_link_place_splits_the_acknowledgements() {
        assert_eq!(
            split_at_link("Reverse Beacon Network data ({}) was used."),
            ("Reverse Beacon Network data (", ") was used.")
        );
        assert_eq!(split_at_link("no link here"), ("no link here", ""));
    }

    #[test]
    fn the_links_are_the_ones_of_the_review() {
        assert_eq!(AUTHOR_URL, "https://www.qrz.com/db/SP9EPS");
        assert_eq!(mailto(), "mailto:sp9eps@interia.pl");
        assert!(LICENSE_URL.ends_with("/LICENSE"));
        assert!(REPO_URL.starts_with("https://github.com/"));
        assert_eq!(SCP_URL, "https://supercheckpartial.com");
        assert_eq!(RBN_URL, "https://www.reversebeacon.net");
        assert!(RBN_URL.ends_with(RBN_DOMAIN));
    }

    /// The About window names the days of the list of ordinary traffic that comes with the program: a later list must not leave the sentence behind.
    #[test]
    fn the_sentence_names_the_days_of_the_list_that_comes_with_the_program() {
        use crate::strings::Lang;
        let list = include_bytes!("../../../databases/active-calls.txt");
        let days = cw_lang::ActiveCalls::from_bytes(list).unwrap();
        // "2025-12-14" as the English sentence writes it
        let english = |day: &str| {
            let months = "January February March April May June July August September October November December";
            let mut parts = day.split('-');
            let (year, month, day) = (parts.next(), parts.next(), parts.next());
            let month: usize = month.unwrap().parse().unwrap();
            let day: u8 = day.unwrap().parse().unwrap();
            let month = months.split(' ').nth(month - 1).unwrap();
            (format!("{day} {month}"), year.unwrap().to_string())
        };
        let [(from, from_year), (to, to_year)] = days.days().unwrap().map(english);
        let from = match from_year == to_year {
            true => from,
            false => format!("{from} {from_year}"),
        };
        let want = format!("{from} to {to} {to_year}");
        let sentence = Lang::En.strings().about_rbn;
        assert!(sentence.contains(&want), "{want} is not in: {sentence}");
    }
}
