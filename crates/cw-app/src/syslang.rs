//! The language of the system, for the first start: on Windows the locale name of the user
//! (`GetUserDefaultLocaleName`: `de-DE`, `pt-BR`, `zh-CN`), which the environment variables of Unix do not give there.
//!
//! The mapping from a locale name to one of our languages is a pure function that is tested on every platform; the call
//! into the system exists on Windows only. It is the one place of the program with `unsafe` (the workspace forbids it
//! elsewhere; `cw-app` denies it and this function allows it, `Cargo.toml` of the crate).

use crate::strings::Lang;

/// The language of a locale name (`de-DE`, `pt-BR`, `zh-CN`, `zh-Hans-CN`, `zh_TW.UTF-8`) of the system, or `None` when the
/// program has no text in it. `pt-BR` is the Brazilian texts, every other `pt…` the European ones; Chinese is offered in the
/// simplified script only, so the traditional one (`zh-TW`, `zh-HK`, `zh-MO`, `zh-Hant…`) is English (SPEC; the operator can
/// choose a language by hand). The page applies the same rule to the languages of the browser.
pub fn lang_of_locale_name(name: &str) -> Option<Lang> {
    let lower = name.trim().to_ascii_lowercase();
    let mut parts = lower.split(['-', '_', '.', '@', ':']);
    if parts.next() == Some("zh") {
        let rest: Vec<&str> = parts.collect();
        // the simplified script wins over the region (`zh-Hans-HK`, `zh-Hans-MO`; L8-C11)
        let traditional = !rest.contains(&"hans")
            && rest
                .iter()
                .any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo"));
        if traditional {
            return Some(Lang::En);
        }
    }
    Lang::from_locale(&lower)
}

/// The locale name the user of the system has chosen (`pt-BR`), `None` when the system gives none or this is not
/// Windows.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn system_locale_name() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    // LOCALE_NAME_MAX_LENGTH of the Windows headers: the longest locale name with its terminating NUL, in UTF-16 units
    const LOCALE_NAME_MAX_LENGTH: usize = 85;
    let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH];
    // SAFETY: `buf` is a writable array of LOCALE_NAME_MAX_LENGTH `u16` that lives through the call, and that length is
    // passed with it, so the function writes inside the array only; it returns the number of units written including the
    // terminating NUL, or 0 on failure. No pointer is kept after the call.
    let written =
        unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), LOCALE_NAME_MAX_LENGTH as i32) };
    let units = usize::try_from(written).ok().filter(|n| *n > 1)?;
    String::from_utf16(buf.get(..units - 1)?).ok()
}

/// The locale name of the user: there is none to ask for outside Windows (the environment variables are read instead).
#[cfg(not(windows))]
pub fn system_locale_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_simplified_script_wins_over_the_region_of_chinese() {
        // L8-C11: Windows and browsers give `zh-Hans-HK` and `zh-Hans-MO`
        for name in [
            "zh-Hans-HK",
            "zh-Hans-MO",
            "zh_Hans_HK",
            "zh-hans-tw",
            "zh-Hans",
        ] {
            assert_eq!(lang_of_locale_name(name), Some(Lang::Zh), "{name}");
        }
        for name in ["zh-TW", "zh-HK", "zh-Hant-HK", "zh-MO"] {
            assert_eq!(lang_of_locale_name(name), Some(Lang::En), "{name}");
        }
    }

    #[test]
    fn locale_names_of_windows_map_to_our_languages() {
        for (name, lang) in [
            ("de-DE", Lang::De),
            ("de-AT", Lang::De),
            ("en-US", Lang::En),
            ("en-GB", Lang::En),
            ("pl-PL", Lang::Pl),
            ("ru-RU", Lang::Ru),
            ("uk-UA", Lang::Uk),
            ("ja-JP", Lang::Ja),
            ("ko-KR", Lang::Ko),
            ("cs-CZ", Lang::Cs),
            ("sv-SE", Lang::Sv),
            ("nl-BE", Lang::Nl),
            ("es-MX", Lang::Es),
            ("fr-CA", Lang::Fr),
            ("it-IT", Lang::It),
            ("zh-CN", Lang::Zh),
            ("zh-SG", Lang::Zh),
            ("zh-Hans-CN", Lang::Zh),
        ] {
            assert_eq!(lang_of_locale_name(name), Some(lang), "{name}");
        }
    }

    #[test]
    fn portuguese_of_brazil_is_the_brazilian_texts_and_the_rest_the_european_ones() {
        assert_eq!(lang_of_locale_name("pt-BR"), Some(Lang::PtBr));
        assert_eq!(lang_of_locale_name("pt-br"), Some(Lang::PtBr));
        assert_eq!(lang_of_locale_name("pt-PT"), Some(Lang::Pt));
        assert_eq!(lang_of_locale_name("pt-AO"), Some(Lang::Pt));
        assert_eq!(lang_of_locale_name("pt"), Some(Lang::Pt));
    }

    #[test]
    fn traditional_chinese_is_english_in_every_form_a_system_writes_it() {
        for name in [
            "zh-TW",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh_TW",
            "zh_TW.UTF-8",
            "zh_HK.UTF-8@euro",
            "ZH-tw",
        ] {
            assert_eq!(lang_of_locale_name(name), Some(Lang::En), "{name}");
        }
        for name in ["zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh-SG", "zh"] {
            assert_eq!(lang_of_locale_name(name), Some(Lang::Zh), "{name}");
        }
    }

    #[test]
    fn languages_without_texts_give_none() {
        for name in ["fi-FI", "nb-NO", "tr-TR", "ar-SA", "", "-"] {
            assert_eq!(lang_of_locale_name(name), None, "{name:?}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn outside_windows_there_is_no_locale_name_to_ask_for() {
        assert_eq!(system_locale_name(), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_gives_a_locale_name_that_looks_like_one() {
        let name = system_locale_name().expect("a locale name");
        assert!(name.len() >= 2 && name.len() < 85, "{name}");
        assert!(
            name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "{name}"
        );
    }

    /// Every `.rs` file under `dir`.
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).expect("source dir").flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// The code of a Rust source with comments and the insides of string and character literals blanked (newlines
    /// stay), so that a keyword in a string or a comment does not count and one after a `//` inside a string does (L7-9).
    fn code_only(src: &str) -> String {
        let c: Vec<char> = src.replace("\r\n", "\n").chars().collect();
        let mut out = String::with_capacity(c.len());
        let mut i = 0;
        let blank = |ch: char| if ch == '\n' { '\n' } else { ' ' };
        while i < c.len() {
            let at = |k: usize| c.get(k).copied().unwrap_or('\0');
            if c[i] == '/' && at(i + 1) == '/' {
                while i < c.len() && c[i] != '\n' {
                    out.push(' ');
                    i += 1;
                }
            } else if c[i] == '/' && at(i + 1) == '*' {
                let mut depth = 0;
                while i < c.len() {
                    if c[i] == '/' && at(i + 1) == '*' {
                        depth += 1;
                        out.push_str("  ");
                        i += 2;
                    } else if c[i] == '*' && at(i + 1) == '/' {
                        depth -= 1;
                        out.push_str("  ");
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        out.push(blank(c[i]));
                        i += 1;
                    }
                }
            } else if c[i] == '"'
                || (c[i] == 'r'
                    && matches!(at(i + 1), '"' | '#')
                    && !is_ident(at(i.wrapping_sub(1))))
            {
                // a string, plain or raw: `r"..."`, `r#"..."#`
                let raw = c[i] == 'r';
                let mut hashes = 0;
                let mut j = i + usize::from(raw);
                while raw && at(j) == '#' {
                    hashes += 1;
                    j += 1;
                }
                if at(j) != '"' {
                    out.push(c[i]);
                    i += 1;
                    continue;
                }
                out.push_str(&" ".repeat(j - i));
                i = j + 1;
                loop {
                    if i >= c.len() {
                        break;
                    }
                    if !raw && c[i] == '\\' {
                        out.push(' ');
                        out.push(blank(at(i + 1)));
                        i += 2;
                    } else if c[i] == '"' && (0..hashes).all(|k| at(i + 1 + k) == '#') {
                        out.push_str(&" ".repeat(1 + hashes));
                        i += 1 + hashes;
                        break;
                    } else {
                        out.push(blank(c[i]));
                        i += 1;
                    }
                }
            } else if c[i] == '\'' {
                // a character literal (`'"'`, `'\n'`) or a lifetime (`'a`)
                let end = if at(i + 1) == '\\' {
                    (i + 2..c.len().min(i + 12)).find(|&k| c[k] == '\'')
                } else if at(i + 2) == '\'' {
                    Some(i + 2)
                } else {
                    None
                };
                match end {
                    Some(e) => {
                        out.push_str(&" ".repeat(e - i + 1));
                        i = e + 1;
                    }
                    None => {
                        out.push('\'');
                        i += 1;
                    }
                }
            } else {
                out.push(c[i]);
                i += 1;
            }
        }
        out
    }

    fn is_ident(ch: char) -> bool {
        ch.is_alphanumeric() || ch == '_'
    }

    /// `(allows, uses)` in the code of a source: the attributes that allow or expect the lint `unsafe_code` (in any form:
    /// `allow(unsafe_code)`, `allow(dead_code, unsafe_code)`, `allow(unsafe_code, reason = "...")`, `expect(...)`), and the
    /// uses of the keyword.
    fn scan_unsafe(src: &str) -> (usize, usize) {
        let kw = ["un", "safe"].concat();
        let lint = format!("{kw}_code");
        let code = code_only(src);
        let words = |t: &str| {
            t.split(|ch: char| !is_ident(ch))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let mut allows = 0;
        let mut rest = code.as_str();
        while let Some(at) = rest.find("#[").or_else(|| rest.find("#![")) {
            let tail = &rest[at..];
            let end = tail.find(']').map_or(tail.len(), |e| e + 1);
            let w = words(&tail[..end]);
            if w.contains(&lint) && (w.iter().any(|x| x == "allow" || x == "expect")) {
                allows += 1;
            }
            rest = &tail[end.max(2)..];
        }
        let uses = words(&code).iter().filter(|x| **x == kw).count();
        (allows, uses)
    }

    #[test]
    fn the_scan_for_the_keyword_reads_code_and_not_comments_or_strings() {
        let kw = ["un", "safe"].concat();
        let lint = format!("{kw}_code");
        // a block after a `//` that lies inside a string on the same line is still found
        let hidden = format!("let u = \"http://x\"; {kw} {{ f() }}");
        assert_eq!(scan_unsafe(&hidden), (0, 1), "{hidden}");
        // the keyword in a comment, a doc comment, a string, a raw string and a block comment is no use
        let quiet = format!(
            "// {kw} here\n/// {kw}\nlet s = \"{kw}\"; let r = r#\"{kw} \" {kw}\"#; /* {kw} */ let c = '\"'; let n = 1;\n"
        );
        assert_eq!(scan_unsafe(&quiet), (0, 0), "{quiet}");
        // the allow in every form, one attribute each
        for attr in [
            format!("#[allow({lint})]"),
            format!("#[allow({lint}, reason = \"the one call\")]"),
            format!("#[allow(dead_code, {lint})]"),
            format!("#![allow({lint})]"),
            format!("#[expect({lint})]"),
            format!("#[allow(\n    {lint},\n    reason = \"x\"\n)]"),
        ] {
            assert_eq!(scan_unsafe(&attr), (1, 0), "{attr}");
        }
        // `deny` and a comment are not an allow
        assert_eq!(scan_unsafe(&format!("#![deny({lint})]")), (0, 0));
        assert_eq!(scan_unsafe(&format!("// #[allow({lint})]")), (0, 0));
        // CRLF line endings change nothing
        let crlf = format!("// {kw}\r\n#[allow({lint})]\r\n{kw} fn f() {{}}\r\n");
        assert_eq!(scan_unsafe(&crlf), (1, 1));
    }

    #[test]
    fn the_one_unsafe_function_is_the_only_one_in_the_crate() {
        // `deny` can be undone by an `allow` anywhere in the crate, `forbid` could not be used here (L6-11), so the
        // sources are scanned: one `allow` of the lint and one block of the keyword, both in this file
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(
            files.len() > 30,
            "the scan found the sources: {}",
            files.len()
        );
        let (mut allows, mut blocks) = (Vec::new(), Vec::new());
        for f in &files {
            let text = std::fs::read_to_string(f)
                .expect("source")
                .replace("\r\n", "\n");
            // this module's own text builds the words at run time; the code above `mod tests` is scanned
            let code = if f.ends_with("syslang.rs") {
                text.split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap_or("")
                    .to_string()
            } else {
                text
            };
            let name = f
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            let (a, b) = scan_unsafe(&code);
            allows.extend(std::iter::repeat_n(name.clone(), a));
            blocks.extend(std::iter::repeat_n(name, b));
        }
        assert_eq!(
            allows,
            ["syslang.rs"],
            "one allow of the lint, in syslang.rs"
        );
        assert_eq!(
            blocks,
            ["syslang.rs"],
            "one use of the keyword, in syslang.rs"
        );
    }
}
