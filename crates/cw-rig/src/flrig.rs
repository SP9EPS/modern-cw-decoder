//! The client of `flrig` (T40.2) over XML-RPC. Methods (from the flrig help page "Configure XmlRpc Server", flrig 2.0.04, read 2026-12-10):
//! `rig.get_vfo` (string with the frequency in Hz), `rig.get_mode` (string), `rig.get_ptt` (int, 0 = receive), `rig.set_frequency`
//! (double in Hz). The HTTP request and the XML are written by hand, one request per connection (`Connection: close`); the parser of the
//! answer knows only `string`, `int`, `i4`, `i8`, `double`, a bare value and `fault`, and reads at most [`MAX_RESPONSE`] bytes.

use crate::error::RigError;
use crate::types::{RigClient, RigMode, RigState};
use crate::{CONNECT_TIMEOUT, FREQ_MAX_HZ, FREQ_MIN_HZ, IO_TIMEOUT, MAX_LINE};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};

/// The most bytes read from the server for one answer (headers and body); more is an error.
pub const MAX_RESPONSE: usize = 3 * MAX_LINE;

/// One value of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum XmlValue {
    /// A `string` (or a bare value).
    Text(String),
    /// An `int`, `i4` or `i8`.
    Int(i64),
    /// A `double`.
    Double(f64),
}

/// The XML body of a call of `method` with at most one parameter (`None` = no parameters, `Some(x)` = a double).
pub fn call_body(method: &str, double_param: Option<f64>) -> String {
    let params = match double_param {
        Some(v) => {
            format!("<params><param><value><double>{v:.6}</double></value></param></params>")
        }
        None => "<params></params>".to_string(),
    };
    format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>{method}</methodName>{params}</methodCall>"
    )
}

/// The HTTP request that carries `body`.
pub fn http_request(host: &str, body: &str) -> String {
    format!(
        "POST /RPC2 HTTP/1.1\r\nHost: {host}\r\nUser-Agent: cw-rig\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Takes the body out of a whole HTTP answer: the status line must say 200, the body ends where the data end.
pub fn http_body(raw: &[u8]) -> Result<&str, RigError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| RigError::Protocol("no header end".into()))?;
    let head =
        std::str::from_utf8(&raw[..split]).map_err(|_| RigError::Protocol("header".into()))?;
    let status = head.lines().next().unwrap_or("");
    let mut parts = status.split_whitespace();
    let version_ok = parts.next().is_some_and(|v| v.starts_with("HTTP/1."));
    if !version_ok || parts.next() != Some("200") {
        return Err(RigError::Protocol("http status".into()));
    }
    std::str::from_utf8(&raw[split + 4..]).map_err(|_| RigError::Protocol("body".into()))
}

/// Parses the body of an answer: the one value of the one parameter; a `fault` is [`RigError::Rig`] with its code.
pub fn parse_response(body: &str) -> Result<XmlValue, RigError> {
    let bad = |what: &str| RigError::Protocol(what.into());
    if body.len() > MAX_RESPONSE || body.matches('<').count() > 64 {
        return Err(bad("too long"));
    }
    let b = body.trim();
    let b = match b.strip_prefix("<?xml") {
        Some(rest) => rest
            .split_once("?>")
            .ok_or_else(|| bad("xml header"))?
            .1
            .trim_start(),
        None => b,
    };
    let inner = b
        .strip_prefix("<methodResponse>")
        .and_then(|r| r.strip_suffix("</methodResponse>"))
        .ok_or_else(|| bad("not a response"))?
        .trim();
    if inner.starts_with("<fault>") {
        // the code of the fault is the first integer after `faultCode`
        let code = inner
            .split_once("faultCode")
            .and_then(|(_, r)| tag_text(r, &["int", "i4"]))
            .and_then(|t| t.trim().parse::<i32>().ok())
            .ok_or_else(|| bad("fault"))?;
        return Err(RigError::Rig(code));
    }
    let value = inner
        .strip_prefix("<params>")
        .and_then(|r| r.trim_start().strip_prefix("<param>"))
        .and_then(|r| r.trim_start().strip_prefix("<value>"))
        .and_then(|r| r.split_once("</value>"))
        .ok_or_else(|| bad("no value"))?
        .0
        .trim();
    typed_value(value)
}

/// The text of the first of the tags `names` in `s` (`<int>12</int>` gives `12`).
fn tag_text<'a>(s: &'a str, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| {
        let open = format!("<{n}>");
        let close = format!("</{n}>");
        let start = s.find(&open)? + open.len();
        let end = s[start..].find(&close)? + start;
        Some(&s[start..end])
    })
}

/// A value: `<string>x</string>`, `<int>1</int>`, `<i4>`, `<i8>`, `<double>1.5</double>` or bare text. Anything else (arrays, structs,
/// entities, nested tags) is an error.
fn typed_value(v: &str) -> Result<XmlValue, RigError> {
    let bad = |w: &str| RigError::Protocol(w.into());
    if v.contains('&') {
        return Err(bad("entity"));
    }
    if let Some(r) = v.strip_prefix('<') {
        let (name, rest) = r.split_once('>').ok_or_else(|| bad("tag"))?;
        let text = rest
            .strip_suffix(&format!("</{name}>"))
            .ok_or_else(|| bad("closing tag"))?;
        if text.contains('<') {
            return Err(bad("nested"));
        }
        return match name {
            "string" => Ok(XmlValue::Text(text.to_string())),
            "int" | "i4" | "i8" => text
                .trim()
                .parse()
                .map(XmlValue::Int)
                .map_err(|_| bad("int")),
            "double" => {
                let d: f64 = text.trim().parse().map_err(|_| bad("double"))?;
                if d.is_finite() {
                    Ok(XmlValue::Double(d))
                } else {
                    Err(bad("double"))
                }
            }
            _ => Err(bad("type")),
        };
    }
    Ok(XmlValue::Text(v.to_string()))
}

/// The frequency of an answer of `rig.get_vfo`: a string, an int or a double of Hz, in range.
pub fn value_to_freq(v: &XmlValue) -> Result<f64, RigError> {
    let f = match v {
        XmlValue::Text(t) => {
            let t = t.trim();
            if t.is_empty() || t.len() > 32 || !t.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return Err(RigError::Protocol("frequency".into()));
            }
            t.parse::<f64>()
                .map_err(|_| RigError::Protocol("frequency".into()))?
        }
        XmlValue::Int(i) => *i as f64,
        XmlValue::Double(d) => *d,
    };
    if !f.is_finite() || !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&f) {
        return Err(RigError::OutOfRange);
    }
    Ok(f)
}

/// The mode of an answer of `rig.get_mode` (`CW`, `CW-R`, `CWR`, `USB`, `LSB`; others are [`RigMode::Other`]).
pub fn value_to_mode(v: &XmlValue) -> Result<RigMode, RigError> {
    let XmlValue::Text(t) = v else {
        return Err(RigError::Protocol("mode".into()));
    };
    let t = t.trim();
    if t.is_empty() || t.len() > 16 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(RigError::Protocol("mode".into()));
    }
    Ok(match t {
        "CW" => RigMode::Cw,
        "CW-R" | "CWR" => RigMode::CwR,
        "USB" => RigMode::Usb,
        "LSB" => RigMode::Lsb,
        _ => RigMode::Other,
    })
}

/// The transmit state of an answer of `rig.get_ptt` (0 = receive).
pub fn value_to_ptt(v: &XmlValue) -> Result<bool, RigError> {
    match v {
        XmlValue::Int(0) => Ok(false),
        XmlValue::Int(1) => Ok(true),
        _ => Err(RigError::Protocol("ptt".into())),
    }
}

/// A connection target of `flrig` (default port 12345).
pub struct FlrigClient {
    addr: String,
}

impl FlrigClient {
    /// A client for `addr` (`host:port`); each request opens its own connection.
    pub fn new(addr: &str) -> Self {
        FlrigClient {
            addr: addr.to_string(),
        }
    }

    fn call(&mut self, method: &str, param: Option<f64>) -> Result<XmlValue, RigError> {
        let target = self
            .addr
            .to_socket_addrs()
            .map_err(|e| RigError::Io(e.to_string()))?
            .next()
            .ok_or_else(|| RigError::Io("no address".into()))?;
        let mut s = TcpStream::connect_timeout(&target, CONNECT_TIMEOUT)?;
        s.set_read_timeout(Some(IO_TIMEOUT))?;
        s.set_write_timeout(Some(IO_TIMEOUT))?;
        let req = http_request(&self.addr, &call_body(method, param));
        s.write_all(req.as_bytes())?;
        let mut raw = Vec::new();
        s.take(MAX_RESPONSE as u64 + 1).read_to_end(&mut raw)?;
        if raw.len() > MAX_RESPONSE {
            return Err(RigError::Protocol("too long".into()));
        }
        parse_response(http_body(&raw)?)
    }
}

impl RigClient for FlrigClient {
    fn poll(&mut self) -> Result<RigState, RigError> {
        let freq_hz = value_to_freq(&self.call("rig.get_vfo", None)?)?;
        let mode = value_to_mode(&self.call("rig.get_mode", None)?)?;
        let ptt = Some(value_to_ptt(&self.call("rig.get_ptt", None)?)?);
        Ok(RigState { freq_hz, mode, ptt })
    }

    fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
        if !hz.is_finite() || !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&hz) {
            return Err(RigError::OutOfRange);
        }
        self.call("rig.set_frequency", Some(hz.round())).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(v: &str) -> String {
        format!("<?xml version=\"1.0\"?><methodResponse><params><param><value>{v}</value></param></params></methodResponse>")
    }

    #[test]
    fn values_of_the_wanted_types_are_parsed() {
        assert_eq!(
            parse_response(&resp("<string>7030000</string>")).unwrap(),
            XmlValue::Text("7030000".into())
        );
        assert_eq!(
            parse_response(&resp("<int>1</int>")).unwrap(),
            XmlValue::Int(1)
        );
        assert_eq!(
            parse_response(&resp("<i4>0</i4>")).unwrap(),
            XmlValue::Int(0)
        );
        assert_eq!(
            parse_response(&resp("<double>7030000.5</double>")).unwrap(),
            XmlValue::Double(7_030_000.5)
        );
        assert_eq!(
            parse_response(&resp("CW")).unwrap(),
            XmlValue::Text("CW".into())
        );
    }

    #[test]
    fn a_fault_gives_its_code_and_other_shapes_are_errors() {
        let f = "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member><name>faultCode</name><value><int>-1</int></value></member><member><name>faultString</name><value><string>x</string></value></member></struct></value></fault></methodResponse>";
        assert_eq!(parse_response(f), Err(RigError::Rig(-1)));
        for bad in [
            "",
            "<html/>",
            &resp("<array><data></data></array>"),
            &resp("<string>a&amp;b</string>"),
            &resp("<string><string>x</string></string>"),
            &resp("<double>NaN</double>"),
            &resp("<int>x</int>"),
        ] {
            assert!(parse_response(bad).is_err(), "{bad}");
        }
        let long = resp(&format!("<string>{}</string>", "9".repeat(MAX_RESPONSE)));
        assert!(parse_response(&long).is_err());
    }

    #[test]
    fn http_status_must_be_200() {
        assert_eq!(
            http_body(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nabc").unwrap(),
            "abc"
        );
        assert!(http_body(b"HTTP/1.1 404 Not Found\r\n\r\nabc").is_err());
        assert!(http_body(b"HTTP/1.1 200 OK\r\nno end").is_err());
        assert!(http_body(b"junk\r\n\r\nabc").is_err());
    }

    #[test]
    fn requests_carry_the_method_and_the_length() {
        let b = call_body("rig.set_frequency", Some(7_030_000.0));
        assert!(b.contains("<methodName>rig.set_frequency</methodName>"));
        assert!(b.contains("<double>7030000.000000</double>"));
        let r = http_request("127.0.0.1:12345", &b);
        assert!(r.starts_with("POST /RPC2 HTTP/1.1\r\n"));
        assert!(r.contains(&format!("Content-Length: {}\r\n", b.len())));
    }

    #[test]
    fn frequencies_modes_and_ptt_are_checked() {
        assert!(
            (value_to_freq(&XmlValue::Text("14250000".into())).unwrap() - 14_250_000.0).abs()
                < 1e-9
        );
        assert!(value_to_freq(&XmlValue::Int(7_030_000)).is_ok());
        assert_eq!(value_to_freq(&XmlValue::Int(10)), Err(RigError::OutOfRange));
        assert!(value_to_freq(&XmlValue::Text("1e7".into())).is_err());
        assert_eq!(
            value_to_mode(&XmlValue::Text("CW-R".into())).unwrap(),
            RigMode::CwR
        );
        assert_eq!(
            value_to_mode(&XmlValue::Text("USB".into())).unwrap(),
            RigMode::Usb
        );
        assert!(value_to_mode(&XmlValue::Int(1)).is_err());
        assert!(value_to_ptt(&XmlValue::Int(2)).is_err());
        assert!(value_to_ptt(&XmlValue::Int(1)).unwrap());
    }
}
