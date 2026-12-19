//! List of serial ports for the TNC port field (T24.8b). Only enumerates names
//! (`serialport::available_ports`); it never opens a port, so no control line is touched.
//! Opening and writing the TNC port stays in `cw_engine::text_sink`.

/// Longest port name kept from the system list (the engine validates names again on open).
const MAX_NAME_CHARS: usize = 64;
/// Most ports shown in the drop-down.
const MAX_PORTS: usize = 64;

/// Where the port names come from; the window uses the system, tests a fake list.
pub trait PortSource {
    /// Names of the serial ports the system reports, or a short reason why it cannot say.
    fn list(&self) -> Result<Vec<String>, String>;
}

/// The operating system's list of serial ports (enumeration only).
pub struct SystemPorts;

impl PortSource for SystemPorts {
    fn list(&self) -> Result<Vec<String>, String> {
        serialport::available_ports()
            .map(|ports| ports.into_iter().map(|p| p.port_name).collect())
            .map_err(|e| e.to_string())
    }
}

/// What the last enumeration found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortList {
    /// Sorted, de-duplicated names usable as the port setting.
    pub names: Vec<String>,
    /// Why the list could not be read (shown as a short grey message).
    pub failure: Option<String>,
    /// True once `refresh` ran since the list was last invalidated.
    pub loaded: bool,
}

impl PortList {
    /// Enumerates the ports again. A failure leaves an empty list and the reason.
    pub fn refresh(&mut self, source: &dyn PortSource) {
        self.loaded = true;
        match source.list() {
            Ok(raw) => {
                self.names = clean_names(raw);
                self.failure = None;
            }
            Err(e) => {
                self.names.clear();
                self.failure = Some(e);
            }
        }
    }

    /// Marks the list as out of date; the next `refresh_if_stale` enumerates again.
    pub fn invalidate(&mut self) {
        self.loaded = false;
    }

    /// Enumerates only when the list was never read or was invalidated (opening the tab).
    pub fn refresh_if_stale(&mut self, source: &dyn PortSource) {
        if !self.loaded {
            self.refresh(source);
        }
    }
}

/// Drops names that cannot be a port setting, sorts (numbers by value) and removes duplicates.
pub fn clean_names(raw: Vec<String>) -> Vec<String> {
    let mut names: Vec<String> = raw
        .into_iter()
        .map(|n| n.trim().to_string())
        .filter(|n| {
            !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS && !n.chars().any(char::is_control)
        })
        .collect();
    names.sort_by_key(|a| natural_key(a));
    names.dedup();
    names.truncate(MAX_PORTS);
    names
}

/// Sort key: the text before the trailing number, then the number (`COM2` before `COM10`).
fn natural_key(name: &str) -> (String, u64, String) {
    let digits = name.chars().rev().take_while(char::is_ascii_digit).count();
    let split = name.len() - digits;
    let number = name[split..].parse().unwrap_or(0);
    (name[..split].to_ascii_uppercase(), number, name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        result: Result<Vec<String>, String>,
        calls: Cell<u32>,
    }

    impl Fake {
        fn ok(names: &[&str]) -> Self {
            Fake {
                result: Ok(names.iter().map(|s| s.to_string()).collect()),
                calls: Cell::new(0),
            }
        }
    }

    impl PortSource for Fake {
        fn list(&self) -> Result<Vec<String>, String> {
            self.calls.set(self.calls.get() + 1);
            self.result.clone()
        }
    }

    #[test]
    fn names_are_sorted_naturally_and_deduplicated() {
        let src = Fake::ok(&["COM10", "COM2", "COM2", "COM1", ""]);
        let mut l = PortList::default();
        l.refresh(&src);
        assert_eq!(l.names, ["COM1", "COM2", "COM10"]);
        assert_eq!(l.failure, None);
    }

    #[test]
    fn unusable_names_are_dropped() {
        let long = "C".repeat(MAX_NAME_CHARS + 1);
        let names = clean_names(vec![
            "COM3\n".into(),
            "CO\u{7}M4".into(),
            long,
            "COM5".into(),
        ]);
        assert_eq!(names, ["COM3", "COM5"]);
    }

    #[test]
    fn the_list_is_capped() {
        let raw: Vec<String> = (0..500).map(|i| format!("COM{i}")).collect();
        assert_eq!(clean_names(raw).len(), MAX_PORTS);
    }

    #[test]
    fn enumeration_happens_on_first_use_and_refresh_only() {
        let src = Fake::ok(&["COM1"]);
        let mut l = PortList::default();
        for _ in 0..100 {
            l.refresh_if_stale(&src);
        }
        assert_eq!(src.calls.get(), 1, "frames do not enumerate");
        l.refresh(&src);
        assert_eq!(src.calls.get(), 2, "the button does");
        l.invalidate();
        l.refresh_if_stale(&src);
        assert_eq!(src.calls.get(), 3, "reopening the tab does");
    }

    #[test]
    fn a_failure_gives_an_empty_list_and_a_reason() {
        let src = Fake {
            result: Err("no enumeration here".into()),
            calls: Cell::new(0),
        };
        let mut l = PortList {
            names: vec!["COM1".into()],
            ..PortList::default()
        };
        l.refresh(&src);
        assert!(l.names.is_empty());
        assert_eq!(l.failure.as_deref(), Some("no enumeration here"));
        assert!(l.loaded, "a failed read is not retried every frame");
    }

    #[test]
    fn the_system_source_does_not_panic() {
        // The result depends on the machine; only the call itself is checked.
        let _ = SystemPorts.list();
    }
}
