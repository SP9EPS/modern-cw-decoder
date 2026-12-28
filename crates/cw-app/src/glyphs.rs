//! Fonts of the window (T24.1, T24.9): the built-in fonts of `egui`, DejaVu Sans and the CJK subsets as fallbacks.
//!
//! `egui` draws only what its fonts contain, and a missing glyph shows up as a square. The
//! built-in fonts lack `✓ ⚑ ⚠ ● ✎` and more, so DejaVu Sans (Bitstream Vera licence, in
//! `assets/fonts/DejaVuSans-LICENSE.txt`) is appended to both families: it is asked only for
//! what the built-in fonts do not have, so the look of normal text does not change. The test
//! below collects every non-ASCII character of the texts and of the source of the window and
//! checks it against the fonts the window really installs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Name of the bundled fallback font in `FontDefinitions`.
const FALLBACK_NAME: &str = "DejaVuSans";

/// DejaVu Sans, embedded in the program (licence next to the file).
static DEJAVU_SANS: &[u8] = include_bytes!("../assets/fonts/DejaVuSans.ttf");

/// Noto Sans CJK (SIL OFL 1.1, `assets/fonts/OFL.txt`), subset to the glyphs of the texts of one language
/// (`tools/i18n/subset-fonts.py`): Japanese, Chinese (simplified) and Korean. They are small, so all three are always
/// installed; the one of the language in use comes first, because the Han shapes differ between the languages.
static NOTO_JA: &[u8] = include_bytes!("../assets/fonts/NotoSansCJK-ja-subset.otf");
static NOTO_ZH: &[u8] = include_bytes!("../assets/fonts/NotoSansCJK-zh-subset.otf");
static NOTO_KO: &[u8] = include_bytes!("../assets/fonts/NotoSansCJK-ko-subset.otf");

/// The bytes of the subset of a CJK language (Japanese for any other), for the file of a film (FUNC5.5).
pub fn cjk_font(lang: crate::strings::Lang) -> &'static [u8] {
    match lang {
        crate::strings::Lang::Zh => NOTO_ZH,
        crate::strings::Lang::Ko => NOTO_KO,
        _ => NOTO_JA,
    }
}

/// The fonts of the window for the language `lang`: the built-in ones, then DejaVu Sans, then the three CJK subsets (the
/// language's own first) as the last fallbacks of the proportional and the monospace family.
pub fn font_definitions_for(lang: crate::strings::Lang) -> egui::FontDefinitions {
    use crate::strings::Lang;
    let mut defs = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        defs.font_data.insert(
            name.to_string(),
            Arc::new(egui::FontData::from_static(bytes)),
        );
    };
    add(FALLBACK_NAME, DEJAVU_SANS);
    add("NotoSansCJK-ja", NOTO_JA);
    add("NotoSansCJK-zh", NOTO_ZH);
    add("NotoSansCJK-ko", NOTO_KO);
    let first = match lang {
        Lang::Zh => "NotoSansCJK-zh",
        Lang::Ko => "NotoSansCJK-ko",
        _ => "NotoSansCJK-ja",
    };
    let mut order = vec![FALLBACK_NAME, first];
    order.extend(
        ["NotoSansCJK-ja", "NotoSansCJK-zh", "NotoSansCJK-ko"]
            .into_iter()
            .filter(|n| *n != first),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let list = defs.families.entry(family).or_default();
        list.extend(order.iter().map(|n| (*n).to_string()));
    }
    defs
}

/// A CJK script that a font of the system can stand in for (the order of the fallbacks follows the language in use).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// Japanese.
    Ja,
    /// Chinese (simplified).
    Zh,
    /// Korean.
    Ko,
}

/// The kind of system the font paths are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// Windows (`<windir>\Fonts`).
    Windows,
    /// Linux and other Unix systems (the Noto CJK of the package `fonts-noto-cjk` and its relatives).
    Unix,
}

/// A font file of the system and the face in it (a `.ttc` holds several).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The file.
    pub path: PathBuf,
    /// The face in the file.
    pub index: u32,
}

/// The fonts of the system that can draw `script`, best first, from the paths where the systems keep them (no search of
/// the disk). `windir` is the Windows folder (`C:\Windows`). The embedded subsets hold the characters of the interface
/// only; a name typed by the operator (an operator in Tokyo writes `東京`) or the name of a sound device needs these.
pub fn system_font_candidates(script: Script, os: Os, windir: &Path) -> Vec<Candidate> {
    let at = |p: PathBuf, index: u32| Candidate { path: p, index };
    match os {
        Os::Windows => {
            let f = windir.join("Fonts");
            match script {
                Script::Ja => vec![
                    at(f.join("YuGothM.ttc"), 0),
                    at(f.join("YuGothR.ttc"), 0),
                    at(f.join("meiryo.ttc"), 0),
                    at(f.join("msgothic.ttc"), 0),
                ],
                Script::Zh => vec![at(f.join("msyh.ttc"), 0), at(f.join("simsun.ttc"), 0)],
                Script::Ko => vec![at(f.join("malgun.ttf"), 0), at(f.join("malgunsl.ttf"), 0)],
            }
        }
        Os::Unix => {
            // Noto Sans CJK in one collection: the faces are Japanese, Korean, simplified Chinese (the order of the file)
            let face = match script {
                Script::Ja => 0,
                Script::Ko => 1,
                Script::Zh => 2,
            };
            [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/OTC/NotoSansCJK-Regular.ttc",
            ]
            .into_iter()
            .map(|p| at(PathBuf::from(p), face))
            .collect()
        }
    }
}

/// The first of `candidates` whose file `exists` says is there.
pub fn first_existing(
    candidates: Vec<Candidate>,
    exists: impl Fn(&Path) -> bool,
) -> Option<Candidate> {
    candidates.into_iter().find(|c| exists(&c.path))
}

/// The scripts in the order the system fonts are asked for: the one of the language in use first (its Han shapes are the
/// right ones), then the others.
pub fn script_order(lang: crate::strings::Lang) -> [Script; 3] {
    use crate::strings::Lang;
    match lang {
        Lang::Zh => [Script::Zh, Script::Ja, Script::Ko],
        Lang::Ko => [Script::Ko, Script::Ja, Script::Zh],
        _ => [Script::Ja, Script::Zh, Script::Ko],
    }
}

/// A font file bigger than this is not read (a collection with every script is some 20 MB; this keeps a damaged or odd
/// file from filling the memory).
const SYSTEM_FONT_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// A system font read into memory.
#[derive(Clone)]
pub struct SystemFont {
    script: Script,
    bytes: Arc<Vec<u8>>,
    index: u32,
}

/// The scripts whose system fonts the language needs: none for the Latin and Cyrillic languages (their interface is
/// drawn by the embedded fonts, and nothing is read from the disk), the three CJK scripts for Japanese, Chinese and
/// Korean, the script of the language first.
pub fn wanted_scripts(lang: crate::strings::Lang) -> Vec<Script> {
    use crate::strings::Lang;
    match lang {
        Lang::Ja | Lang::Zh | Lang::Ko => script_order(lang).to_vec(),
        _ => Vec::new(),
    }
}

/// Whether `bytes` look like a font egui can take, and `index` is a face of it: a cheap check of the headers that cannot
/// panic (a font collection `ttcf` must have more than `index` faces; a single font has index 0).
pub fn font_header_ok(bytes: &[u8], index: u32) -> bool {
    let tag = match bytes.get(..4) {
        Some(t) => t,
        None => return false,
    };
    if tag == b"ttcf" {
        let count = bytes
            .get(8..12)
            .map(|n| u32::from_be_bytes([n[0], n[1], n[2], n[3]]));
        return matches!(count, Some(n) if n > 0 && index < n);
    }
    index == 0 && matches!(tag, [0, 1, 0, 0] | b"OTTO" | b"true" | b"typ1")
}

impl Script {
    /// A character of the script that a font for it must draw (東京, 东京, 서울): the check of [`font_is_usable`].
    pub fn probe_char(self) -> char {
        match self {
            Script::Ja => '\u{6771}',
            Script::Zh => '\u{4E1C}',
            Script::Ko => '\u{C11C}',
        }
    }
}

/// Serializes the temporary panic hook of [`font_is_usable`] (the hook is process-wide).
static TRIAL_HOOK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The trial of one font in a context of its own: the font alone in the family, a frame run, then explicit checks that do
/// not depend on a `debug_assert!` of egui (a release build has none): the font has the glyph of `probe`, and that glyph
/// and a row of text have a finite, positive size. May panic when egui cannot parse the file (the caller catches it).
fn trial_of_font(bytes: Arc<Vec<u8>>, index: u32, probe: char) -> bool {
    let ctx = egui::Context::default();
    let mut defs = egui::FontDefinitions::empty();
    defs.font_data.insert(
        "trial".to_string(),
        Arc::new(egui::FontData::from_blob(
            bytes as egui::epaint::text::Blob,
            index,
        )),
    );
    defs.families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .push("trial".to_string());
    ctx.set_fonts(defs);
    let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
    out.textures_delta.clear();
    let id = egui::FontId::proportional(14.0);
    let (has, width, row) = ctx.fonts_mut(|f| {
        (
            f.has_glyph(&id, probe),
            f.glyph_width(&id, probe),
            f.row_height(&id),
        )
    });
    let good = |x: f32| x.is_finite() && x > 0.0;
    has && good(width) && good(row)
}

/// Whether egui can build a family with this font and draw `script` with it. egui panics on a font it cannot parse, so
/// the trial runs in its own context under `catch_unwind` (that panic is only this check's: the font is then left out), and
/// the rest is checked explicitly, so that release and debug builds agree (L7-1): the font must have the probe glyph of
/// the script with a finite, positive size and row height. The panic message of a rejected file is not printed (a
/// temporary hook, L7-4). A bad file is "no fallback", never a crash.
pub fn font_is_usable(bytes: &Arc<Vec<u8>>, index: u32, script: Script) -> bool {
    if !font_header_ok(bytes, index) {
        return false;
    }
    let bytes = Arc::clone(bytes);
    let probe = script.probe_char();
    // one trial at a time: the hook is global; a panic of another thread still goes to the hook that was there
    let _lock = TRIAL_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    let previous = Arc::new(std::panic::take_hook());
    let mine = std::thread::current().id();
    let forward = Arc::clone(&previous);
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() != mine {
            forward(info);
        }
    }));
    let ok = std::panic::catch_unwind(move || trial_of_font(bytes, index, probe)).unwrap_or(false);
    let _ = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| previous(info)));
    ok
}

/// Reads the font of `candidate` with `std::fs` only; any failure (no file, too big, unreadable) is `None`.
fn read_font(candidate: &Candidate) -> Option<Arc<Vec<u8>>> {
    let meta = std::fs::metadata(&candidate.path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > SYSTEM_FONT_MAX_BYTES {
        return None;
    }
    std::fs::read(&candidate.path).ok().map(Arc::new)
}

/// Reads the system fonts of `scripts` from the candidate lists `candidates_of` gives (a font that is not there, or that
/// `egui` could not use, is left out without a word). A collection that serves several scripts (Noto CJK) is read and
/// checked once. Nothing is kept: the caller owns the bytes, and they are freed when the fonts are replaced.
pub fn load_system_fonts(
    scripts: &[Script],
    candidates_of: impl Fn(Script) -> Vec<Candidate>,
) -> Vec<SystemFont> {
    let mut cache: Vec<(PathBuf, Arc<Vec<u8>>)> = Vec::new();
    let mut out = Vec::new();
    for &script in scripts {
        // the best candidate that is a file; when egui cannot use it the next one is tried
        let mut rest = candidates_of(script);
        while let Some(c) = first_existing(rest.clone(), |p| p.is_file()) {
            rest.retain(|x| *x != c);
            let bytes = match cache.iter().find(|(p, _)| *p == c.path) {
                Some((_, b)) => Arc::clone(b),
                None => match read_font(&c) {
                    Some(b) => {
                        cache.push((c.path.clone(), Arc::clone(&b)));
                        b
                    }
                    None => continue,
                },
            };
            if !font_is_usable(&bytes, c.index, script) {
                continue;
            }
            out.push(SystemFont {
                script,
                bytes,
                index: c.index,
            });
            break;
        }
    }
    out
}

/// The paths of this system's fonts for `script` (`SystemRoot` for Windows).
fn this_system_candidates(script: Script) -> Vec<Candidate> {
    let os = if cfg!(windows) { Os::Windows } else { Os::Unix };
    let windir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    system_font_candidates(script, os, &windir)
}

#[cfg(test)]
thread_local! {
    /// The tests of the window run on the embedded fonts only, so that what they say does not depend on the machine; a
    /// test that wants system fonts puts them here (per thread).
    static TEST_SYSTEM_FONTS: std::cell::RefCell<Option<Vec<SystemFont>>> = const { std::cell::RefCell::new(None) };
}

/// For the tests of the window: the system fonts the next [`definitions`] of this thread add (`None` = none).
#[cfg(test)]
pub(crate) fn set_test_system_fonts(fonts: Option<Vec<SystemFont>>) {
    TEST_SYSTEM_FONTS.with(|f| *f.borrow_mut() = fonts);
}

/// For the tests of the window: the real system fonts of this machine for `lang` (empty when none are installed).
#[cfg(test)]
pub(crate) fn load_this_system_fonts(lang: crate::strings::Lang) -> Vec<SystemFont> {
    load_system_fonts(&wanted_scripts(lang), this_system_candidates)
}

/// The system fonts for `lang`: read from the disk when the language is Japanese, Chinese or Korean, none otherwise.
fn system_fonts_for(lang: crate::strings::Lang) -> Vec<SystemFont> {
    #[cfg(test)]
    {
        let _ = lang;
        TEST_SYSTEM_FONTS.with(|f| f.borrow().clone().unwrap_or_default())
    }
    #[cfg(not(test))]
    {
        let scripts = wanted_scripts(lang);
        if scripts.is_empty() {
            Vec::new()
        } else {
            load_system_fonts(&scripts, this_system_candidates)
        }
    }
}

/// Adds `fonts` after everything else in both families: the embedded subsets come first, so the look of the
/// interface does not change; the system fonts only draw what the subsets do not have (the order follows `lang`).
pub fn add_system_fonts(
    defs: &mut egui::FontDefinitions,
    fonts: &[SystemFont],
    lang: crate::strings::Lang,
) {
    let mut names = Vec::new();
    for script in script_order(lang) {
        for f in fonts.iter().filter(|f| f.script == script) {
            let name = format!("system-cjk-{script:?}").to_lowercase();
            defs.font_data.insert(
                name.clone(),
                Arc::new(egui::FontData::from_blob(
                    Arc::clone(&f.bytes) as egui::epaint::text::Blob,
                    f.index,
                )),
            );
            names.push(name);
        }
    }
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        defs.families
            .entry(family)
            .or_default()
            .extend(names.iter().cloned());
    }
}

/// The complete fonts of the window for `lang`: the embedded ones, and for Japanese, Chinese and Korean the system CJK
/// fonts too (read now, not kept anywhere: when the language changes back, the bytes are freed with the old
/// definitions). The one function for the start of the program and for a change of the language.
pub fn definitions(lang: crate::strings::Lang) -> egui::FontDefinitions {
    let mut defs = font_definitions_for(lang);
    let fonts = system_fonts_for(lang);
    add_system_fonts(&mut defs, &fonts, lang);
    defs
}

/// Installs the fonts of the window; call once, before the first frame (the window calls [`definitions`] again when the
/// language changes: the order of the CJK fonts follows it). (The tests of the window run on the embedded fonts only.)
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions(crate::strings::lang()));
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_paths_of_the_system_fonts_are_the_known_ones() {
        let win = Path::new("C:\\Windows");
        let ja = system_font_candidates(Script::Ja, Os::Windows, win);
        assert_eq!(ja[0].path, win.join("Fonts").join("YuGothM.ttc"));
        assert_eq!(
            system_font_candidates(Script::Zh, Os::Windows, win)[0].path,
            win.join("Fonts").join("msyh.ttc")
        );
        assert_eq!(
            system_font_candidates(Script::Ko, Os::Windows, win)[0].path,
            win.join("Fonts").join("malgun.ttf")
        );
        // Linux: the faces of the Noto CJK collection are Japanese, Korean, Chinese
        let faces: Vec<u32> = [Script::Ja, Script::Ko, Script::Zh]
            .into_iter()
            .map(|s| system_font_candidates(s, Os::Unix, win)[0].index)
            .collect();
        assert_eq!(faces, [0, 1, 2]);
        assert!(system_font_candidates(Script::Ja, Os::Unix, win)
            .iter()
            .any(|c| c.path.ends_with("opentype/noto/NotoSansCJK-Regular.ttc")));
    }

    #[test]
    fn the_first_font_that_exists_is_taken_and_none_is_fine() {
        let win = Path::new("C:\\Windows");
        let cands = system_font_candidates(Script::Ja, Os::Windows, win);
        let second = cands[1].path.clone();
        let got = first_existing(cands.clone(), |p| p == second).expect("the second one exists");
        assert_eq!(got.path, second);
        assert_eq!(first_existing(cands, |_| false), None);
    }

    #[test]
    fn the_system_font_of_the_language_in_use_comes_first() {
        use crate::strings::Lang;
        assert_eq!(script_order(Lang::Zh)[0], Script::Zh);
        assert_eq!(script_order(Lang::Ko)[0], Script::Ko);
        assert_eq!(script_order(Lang::Ja)[0], Script::Ja);
        assert_eq!(script_order(Lang::De)[0], Script::Ja);
        for l in Lang::ALL {
            let mut o = script_order(l).to_vec();
            o.sort_by_key(|s| format!("{s:?}"));
            assert_eq!(o.len(), 3);
        }
    }

    #[test]
    fn a_font_file_that_is_not_there_or_too_odd_is_left_out_silently() {
        let c = |p: &str| Candidate {
            path: PathBuf::from(p),
            index: 0,
        };
        assert!(read_font(&c("/no/such/font.ttc")).is_none());
        assert!(read_font(&c("/")).is_none(), "a folder is no font");
    }

    #[test]
    fn only_the_cjk_languages_want_system_fonts() {
        use crate::strings::Lang;
        for l in Lang::ALL {
            let w = wanted_scripts(l);
            match l {
                Lang::Ja | Lang::Zh | Lang::Ko => {
                    assert_eq!(w.len(), 3, "{l:?}");
                    assert_eq!(w[0], script_order(l)[0]);
                }
                _ => assert!(w.is_empty(), "{l:?} reads nothing from the disk"),
            }
        }
    }

    #[test]
    fn the_headers_of_a_font_are_checked_without_panicking() {
        assert!(!font_header_ok(&[], 0));
        assert!(!font_header_ok(&[0; 1000], 0), "zero bytes are no font");
        assert!(font_header_ok(&[0, 1, 0, 0, 9, 9], 0));
        assert!(
            !font_header_ok(&[0, 1, 0, 0, 9, 9], 1),
            "a single font has index 0"
        );
        assert!(!font_header_ok(b"ttcf", 0), "a cut collection header");
        let mut ttc = b"ttcf\0\x01\0\0".to_vec();
        ttc.extend_from_slice(&3u32.to_be_bytes());
        assert!(font_header_ok(&ttc, 2));
        assert!(!font_header_ok(&ttc, 3), "the face is not there");
    }

    /// A header with no tables: egui panics while it parses this one.
    const PANICKING_FONT: &[u8] = b"\0\x01\0\0\0\0\0\0";

    #[test]
    fn a_font_that_is_no_font_fails_the_explicit_checks_in_every_build() {
        // L7-1: none of these depends on a `debug_assert!` of egui; run in debug and in release
        let inputs: [&[u8]; 5] = [
            b"OTTO this is not a font",
            b"\0\x01\0\0 this is not a font at all, only a header",
            b"true\0\0\0\0 junk",
            b"\0\x01\0\0\0\x01\0\x10\0\0\0\0 junk junk junk junk junk junk",
            PANICKING_FONT,
        ];
        for b in inputs {
            let bytes = Arc::new(b.to_vec());
            for script in [Script::Ja, Script::Zh, Script::Ko] {
                assert!(
                    !font_is_usable(&bytes, 0, script),
                    "{:?} is no font for {script:?}",
                    &b[..8.min(b.len())]
                );
            }
        }
    }

    #[test]
    fn a_rejected_font_prints_no_panic_and_the_hook_is_put_back() {
        // L7-4: the hook counts the panics of this thread
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEEN: AtomicUsize = AtomicUsize::new(0);
        let me = std::thread::current().id();
        {
            let _l = TRIAL_HOOK.lock().unwrap_or_else(|e| e.into_inner());
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if std::thread::current().id() == me {
                    SEEN.fetch_add(1, Ordering::SeqCst);
                } else {
                    before(info);
                }
            }));
        }
        let bytes = Arc::new(PANICKING_FONT.to_vec());
        // the trial itself does panic (egui cannot parse it) ...
        let direct = std::panic::catch_unwind(|| trial_of_font(Arc::clone(&bytes), 0, '\u{6771}'));
        assert!(direct.is_err(), "the file makes egui panic");
        assert_eq!(SEEN.load(Ordering::SeqCst), 1, "the direct trial prints");
        // ... and the check swallows it
        assert!(!font_is_usable(&bytes, 0, Script::Ja));
        assert_eq!(SEEN.load(Ordering::SeqCst), 1, "the check prints nothing");
        // the hook that was there is back
        let _ = std::panic::catch_unwind(|| std::panic::panic_any("a later panic"));
        assert_eq!(SEEN.load(Ordering::SeqCst), 2, "the hook was put back");
        let _l = TRIAL_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = std::panic::take_hook();
    }

    #[test]
    fn a_damaged_font_file_is_no_fallback_and_no_crash() {
        let dir = cw_testkit::temp_dir().join(format!("cw-font-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let zero = dir.join("zero.ttc");
        std::fs::write(&zero, vec![0u8; 1000]).expect("write");
        let garbage = dir.join("garbage.ttf");
        std::fs::write(
            &garbage,
            b"\0\x01\0\0 this is not a font at all, only a header",
        )
        .expect("write");
        let empty = dir.join("empty.ttf");
        std::fs::write(&empty, b"").expect("write");
        for p in [&zero, &garbage, &empty] {
            let list = vec![Candidate {
                path: p.clone(),
                index: 0,
            }];
            let got = load_system_fonts(&[Script::Ja], |_| list.clone());
            assert!(got.is_empty(), "{p:?} gives no font");
        }
        // a real collection with a face it does not have
        let noto = system_font_candidates(Script::Ja, Os::Unix, Path::new("/"));
        if let Some(c) = noto.iter().find(|c| c.path.is_file()) {
            let bad = vec![Candidate {
                path: c.path.clone(),
                index: 42,
            }];
            assert!(load_system_fonts(&[Script::Ja], |_| bad.clone()).is_empty());
            // the same collection cut to 4 KB (an interrupted installation): no font, no panic
            if let Ok(bytes) = std::fs::read(&c.path) {
                let cut = dir.join("cut.ttc");
                std::fs::write(&cut, &bytes[..4096.min(bytes.len())]).expect("write");
                let cut_list = vec![Candidate {
                    path: cut,
                    index: 0,
                }];
                assert!(load_system_fonts(&[Script::Ja], |_| cut_list.clone()).is_empty());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_installed_noto_cjk_draws_the_characters_the_subsets_lack() {
        // the Linux path of the package `fonts-noto-cjk`; where it is not installed the system fonts are none and the test
        // has nothing to check (the paths are tested above)
        let fonts = load_system_fonts(
            &wanted_scripts(crate::strings::Lang::Ja),
            this_system_candidates,
        );
        if fonts.is_empty() {
            return;
        }
        let has = |with_system: bool, c: char| {
            let ctx = egui::Context::default();
            let mut defs = font_definitions_for(crate::strings::Lang::Ja);
            if with_system {
                add_system_fonts(&mut defs, &fonts, crate::strings::Lang::Ja);
            }
            ctx.set_fonts(defs);
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
            out.textures_delta.clear();
            ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), c))
        };
        // 東京 (Tokyo) and 서울 (Seoul) are not in the texts of the interface
        for c in ['東', '京', '울', '李'] {
            assert!(!has(false, c), "{c} is not in the subsets");
            assert!(has(true, c), "{c} comes from the system font");
        }
    }

    /// Sources of the window, without their test modules and comment lines.
    fn sources() -> Vec<(&'static str, &'static str)> {
        macro_rules! src {
            ($($f:literal),* $(,)?) => { vec![$(($f, include_str!($f))),*] };
        }
        src![
            "alert.rs",
            "alert_ui.rs",
            "app.rs",
            "callpanel.rs",
            "cards.rs",
            "compact.rs",
            "demo.rs",
            "mycall_ui.rs",
            "portlist.rs",
            "recording.rs",
            "revision.rs",
            "rules.rs",
            "selfcheck.rs",
            "session.rs",
            "session_ui.rs",
            "settings.rs",
            "settings_ui.rs",
            "shortcuts.rs",
            "source.rs",
            "state.rs",
            "statusbar.rs",
            "textpanel.rs",
            "theme.rs",
            "tnc.rs",
            "topbar.rs",
            "tutorial.rs",
            "transcript.rs",
            "waterfall_ui.rs",
            "workspace.rs",
        ]
    }

    fn code_chars() -> BTreeSet<(char, &'static str)> {
        let mut out = BTreeSet::new();
        for (name, text) in sources() {
            let code = text.split("#[cfg(test)]").next().unwrap_or("");
            for line in code.lines() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for c in line.chars().filter(|c| !c.is_ascii()) {
                    out.insert((c, name));
                }
            }
        }
        out
    }

    #[test]
    fn every_ui_glyph_is_in_the_fonts() {
        let ctx = egui::Context::default();
        super::install(&ctx);
        // fonts exist only after the first pass
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let families = [
            ("proportional", egui::FontId::proportional(14.0)),
            ("monospace", egui::FontId::monospace(14.0)),
        ];
        let mut missing: Vec<String> = Vec::new();
        let mut check = |c: char, origin: &str| {
            if c.is_control() {
                return;
            }
            for (fam, id) in &families {
                if !ctx.fonts_mut(|f| f.has_glyph(id, c)) {
                    missing.push(format!("U+{:04X} '{c}' ({fam}) in {origin}", c as u32));
                }
            }
        };
        for lang in crate::strings::Lang::ALL {
            for (field, text) in lang.strings().all() {
                for c in text.chars() {
                    check(c, &format!("strings {}.{field}", lang.code()));
                }
            }
            // the name in the list of languages is drawn in every language
            for c in lang.name().chars() {
                check(c, &format!("the name of {}", lang.code()));
            }
        }
        for (c, file) in code_chars() {
            check(c, file);
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "glyphs missing in the fonts:\n{}",
            missing.join("\n")
        );
    }
}
