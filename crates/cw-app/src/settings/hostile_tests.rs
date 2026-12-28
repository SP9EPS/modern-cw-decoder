//! Security task S2: a settings file from outside gives the defaults or a sanitised value.

use super::*;
use cw_testkit::hostile;

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-settings-hostile-{}-{name}", std::process::id()))
}

#[test]
fn garbage_files_never_panic() {
    let valid = serde_json::to_string(&Settings::default()).unwrap();
    let p = tmp("garbage.json");
    for c in hostile::all_for(valid.as_bytes(), 91) {
        std::fs::write(&p, &c).unwrap();
        let (s, _) = Settings::load_checked(&p);
        // what loads must configure an engine without a panic
        let _ = s.to_engine_config(12_000);
        let _ = s.to_engine_config(0);
    }
    std::fs::remove_file(&p).ok();
    assert!(
        Settings::load_checked(&p).1.is_none(),
        "a missing file gives the defaults"
    );
}

#[test]
fn numeric_fields_at_extremes_are_sanitised() {
    let valid = serde_json::to_value(Settings::default()).unwrap();
    let serde_json::Value::Object(map) = &valid else {
        panic!("settings are an object")
    };
    let p = tmp("extreme.json");
    for (k, v) in map {
        if !v.is_number() && !v.is_array() {
            continue;
        }
        for e in [
            "0",
            "-1",
            "1e308",
            "-1e308",
            "4294967295",
            "18446744073709551615",
        ] {
            let mut m = map.clone();
            m.insert(
                k.clone(),
                serde_json::from_str(e).unwrap_or(serde_json::Value::Null),
            );
            std::fs::write(&p, serde_json::to_string(&m).unwrap()).unwrap();
            let (s, _) = Settings::load_checked(&p);
            let _ = s.to_engine_config(12_000);
        }
    }
    std::fs::remove_file(&p).ok();
}

#[test]
fn a_settings_file_over_the_limit_gives_the_defaults_and_is_told() {
    let p = tmp("big.json");
    let big = format!(
        "{{\"notes\":\"{}\"}}",
        hostile::long_line('x', cw_core::limits::MAX_SETTINGS_BYTES as usize)
    );
    std::fs::write(&p, big).unwrap();
    let (s, note) = Settings::load_checked(&p);
    std::fs::remove_file(&p).ok();
    assert_eq!(s, Settings::default());
    // told since FUNC7.5: in silence the next save wrote over the file
    assert!(note.is_some());
}
