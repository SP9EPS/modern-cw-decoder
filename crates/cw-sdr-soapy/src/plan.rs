//! The decisions of the adapter that need no SoapySDR: the choice of the stream format and its scale, the checks of the
//! read-back values, the validation of what comes from the pipe and the list of bias-T keys. Always compiled, so the
//! stub build and the tests without the library cover them.

use cw_sdr::DeviceError;

/// Longest device label accepted from the pipe (bytes); the protocol limit of a text field.
pub const MAX_LABEL: usize = 256;
/// Longest value inside a label (bytes).
pub const MAX_VALUE: usize = 64;
/// Most `key=value` pairs in a label.
pub const MAX_PAIRS: usize = 6;
/// The keys a label may hold. Anything else is refused before it reaches SoapySDR.
pub const LABEL_KEYS: [&str; 6] = ["driver", "type", "serial", "index", "device_id", "hardware"];
/// A sample rate that differs from the requested one by more than this (Hz) was not applied.
pub const RATE_TOLERANCE_HZ: f64 = 0.5;
/// A centre frequency that differs from the requested one by more than this (Hz) was not applied.
pub const CENTER_TOLERANCE_HZ: f64 = 1000.0;
/// Longest antenna name accepted (bytes).
pub const MAX_ANTENNA: usize = 256;
/// Setting keys that drivers use for the bias tee (antenna power), tried one by one. The safe wrapper of SoapySDR cannot
/// list the settings of a device, so a key is used only when the device answers to a read of it.
pub const BIAS_KEYS: [&str; 7] = [
    "biasT_ctrl",
    "biastee",
    "bias_tee",
    "biasT",
    "bias_tx",
    "biastee_rx",
    "bias",
];

/// How the helper reads samples from the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamFormat {
    /// Complex signed 16-bit integers (SoapySDR `CS16`).
    Cs16,
    /// Complex 32-bit floats (SoapySDR `CF32`).
    Cf32,
}

impl StreamFormat {
    /// The SoapySDR name of the format.
    pub fn soapy_name(self) -> &'static str {
        match self {
            StreamFormat::Cs16 => "CS16",
            StreamFormat::Cf32 => "CF32",
        }
    }
}

/// The chosen stream format and the factor that turns a sample into a value with full scale 1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FormatPlan {
    /// What to read.
    pub format: StreamFormat,
    /// Multiply a sample by this to get full scale = 1.0.
    pub scale: f32,
    /// ADC resolution derived from the native format, when it is known.
    pub adc_bits: Option<u32>,
}

/// The ADC resolution a device reports through its native stream format: the width of an integer format, narrowed by its
/// full scale for signed ones (`round(log2(full scale)) + 1`). `None` for float formats and anything unknown.
pub fn adc_bits(native: &str, full_scale: f64) -> Option<u32> {
    let (signed, width) = match native.to_ascii_uppercase().as_str() {
        "CS4" => (true, 4),
        "CS8" => (true, 8),
        "CS12" => (true, 12),
        "CS16" => (true, 16),
        "CS32" => (true, 32),
        "CU4" => (false, 4),
        "CU8" => (false, 8),
        "CU12" => (false, 12),
        "CU16" => (false, 16),
        "CU32" => (false, 32),
        _ => return None,
    };
    if signed && full_scale.is_finite() && full_scale >= 2.0 {
        let bits = full_scale.log2().round() as u32 + 1;
        Some(bits.min(width))
    } else {
        Some(width)
    }
}

/// Chooses the stream format: `CS16` when the ADC has at most 16 bits, otherwise `CF32`; the format must be one the device
/// offers (the other one is the fallback). The scale comes from the native format when the stream uses it (`1 / full
/// scale`); a converted stream has the scale of its format (`CS16`: 32768, `CF32`: 1.0), as SoapySDR converters give.
pub fn choose_format(
    native: &str,
    full_scale: f64,
    offered: &[String],
) -> Result<FormatPlan, DeviceError> {
    let has = |n: &str| offered.iter().any(|o| o.eq_ignore_ascii_case(n));
    let bits = adc_bits(native, full_scale);
    let prefer_cs16 = bits.is_some_and(|b| b <= 16);
    let format = match (prefer_cs16, has("CS16"), has("CF32")) {
        (true, true, _) | (false, true, false) => StreamFormat::Cs16,
        (_, _, true) => StreamFormat::Cf32,
        _ => {
            return Err(DeviceError::Unsupported(
                "the device offers neither CS16 nor CF32".to_string(),
            ))
        }
    };
    let default_full = match format {
        StreamFormat::Cs16 => 32768.0,
        StreamFormat::Cf32 => 1.0,
    };
    // a native full scale that cannot be right for the format (an `i16` holds at most 32768) is ignored
    let plausible = match format {
        StreamFormat::Cs16 => (2.0..=32768.0).contains(&full_scale),
        StreamFormat::Cf32 => full_scale.is_finite() && full_scale > 0.0,
    };
    let full = if native.eq_ignore_ascii_case(format.soapy_name()) && plausible {
        full_scale
    } else {
        default_full
    };
    Ok(FormatPlan {
        format,
        scale: (1.0 / full) as f32,
        adc_bits: bits,
    })
}

fn value_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= MAX_VALUE
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Checks a device label received from the pipe and returns it in the form `key=value,key=value`. Only the keys of
/// [`LABEL_KEYS`] are accepted, each once, with values of letters, digits and `. _ : -`; at least `driver` or `type` must
/// be present. Refuses anything else, so no text of the other side reaches SoapySDR unchecked.
pub fn validate_label(label: &str) -> Result<String, DeviceError> {
    let bad = |why: &str| DeviceError::Refused(format!("invalid device label: {why}"));
    if label.len() > MAX_LABEL {
        return Err(bad("too long"));
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut out = String::new();
    for pair in label.split(',') {
        let (k, v) = pair.split_once('=').ok_or_else(|| bad("not key=value"))?;
        let (k, v) = (k.trim(), v.trim());
        if !LABEL_KEYS.contains(&k) {
            return Err(bad("unknown key"));
        }
        if seen.contains(&k) {
            return Err(bad("repeated key"));
        }
        if !value_ok(v) {
            return Err(bad("bad value"));
        }
        seen.push(k);
        if seen.len() > MAX_PAIRS {
            return Err(bad("too many pairs"));
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(k);
        out.push('=');
        out.push_str(v);
    }
    if !seen.contains(&"driver") && !seen.contains(&"type") {
        return Err(bad("no driver"));
    }
    Ok(out)
}

/// Checks an antenna name from the pipe (no NUL, not empty, at most [`MAX_ANTENNA`] bytes).
pub fn validate_antenna(name: &str) -> Result<(), DeviceError> {
    if name.is_empty() || name.len() > MAX_ANTENNA || name.contains('\0') {
        Err(DeviceError::Refused("invalid antenna name".to_string()))
    } else {
        Ok(())
    }
}

/// The sample rate the device reports after it was asked for `requested`: `Refused` when it differs by more than
/// [`RATE_TOLERANCE_HZ`] or cannot be a rate; otherwise the rate in force.
pub fn check_rate(requested: u32, actual: f64) -> Result<u32, DeviceError> {
    if !actual.is_finite() || actual < 1.0 || actual > f64::from(u32::MAX) {
        return Err(DeviceError::Refused(format!(
            "the device reports sample rate {actual}"
        )));
    }
    if (actual - f64::from(requested)).abs() > RATE_TOLERANCE_HZ {
        return Err(DeviceError::Refused(format!(
            "sample rate {requested} Hz not applied: the device uses {actual} Hz"
        )));
    }
    Ok(actual.round() as u32)
}

/// The centre frequency the device reports after it was asked for `requested`: `Refused` when it differs by more than
/// [`CENTER_TOLERANCE_HZ`]; otherwise the frequency in force.
pub fn check_center(requested: f64, actual: f64) -> Result<f64, DeviceError> {
    if !actual.is_finite() || (actual - requested).abs() > CENTER_TOLERANCE_HZ {
        return Err(DeviceError::Refused(format!(
            "centre {requested} Hz not applied: the device uses {actual} Hz"
        )));
    }
    Ok(actual)
}

/// Whether a bias-T setting value read from a driver means "on" (`true`, `1`, `on`, `yes`, `enabled`, any case).
pub fn bias_is_on(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "on" | "yes" | "enabled"
    )
}

/// Whether a bias-T setting value read from a driver clearly means "off" (`false`, `0`, `off`, `no`, `disabled`, any
/// case). The read-back after switching the bias tee off must give one of these: an empty, unknown or unreadable value
/// is not taken as "off" (decision D11).
pub fn bias_is_off(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "off" | "no" | "disabled"
    )
}

/// The centre frequency range of a device from its ranges `(min, max)`: the lowest minimum and the highest maximum.
/// `(0, MAX_CENTER_HZ)` of the protocol when there are no usable ranges (none, not finite, or a minimum above the
/// maximum), so the result is always ordered.
pub fn center_range(ranges: &[(f64, f64)]) -> (f64, f64) {
    let lo = ranges.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
    let hi = ranges.iter().map(|r| r.1).fold(f64::NEG_INFINITY, f64::max);
    if lo.is_finite() && hi.is_finite() && lo <= hi {
        (lo, hi)
    } else {
        (0.0, cw_sdr::proto::MAX_CENTER_HZ)
    }
}

/// The discrete sample rates of a device from its ranges `(min, max, step)`. Empty when a range is continuous (the device
/// takes any rate inside it), when there are no ranges, or when the list would exceed 256 entries.
pub fn discrete_rates(ranges: &[(f64, f64, f64)]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for &(lo, hi, _) in ranges {
        if !hi.is_finite()
            || (hi - lo).abs() > 0.5
            || !lo.is_finite()
            || lo < 1.0
            || lo > f64::from(u32::MAX)
        {
            return Vec::new();
        }
        let r = lo.round() as u32;
        if !out.contains(&r) {
            out.push(r);
        }
        if out.len() > 256 {
            return Vec::new();
        }
    }
    out.sort_unstable();
    out
}

/// The highest working rate the decoder takes (`cw_iq::ddc::check_decoding_rate`): a decimated stream stays at or below it.
pub const MAX_WORK_RATE: u32 = 384_000;
/// The working rates are whole multiples of this (Hz): the receiver mode decimates the stream to 8 kHz audio by a whole factor.
pub const WORK_RATE_STEP: u32 = 8_000;
/// The highest device rate the helper decimates (frames per second): above it the filters would cost more than a core.
pub const MAX_DECIMATED_INPUT: u32 = 12_000_000;
/// The largest prime factor of a decimation ratio that `cw_sdr::decimate::Decimator` accepts.
const MAX_RATIO_PRIME: u32 = 61;

/// What the helper knows about one family of receivers (T44.27). Nothing here was verified on hardware: the numbers come
/// from the public specifications of the receivers and of their SoapySDR modules and are checked on a real device in T44.28.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceProfile {
    /// Short name of the family (the SoapySDR driver key in lower case).
    pub id: &'static str,
    /// Name for messages.
    pub name: &'static str,
    /// Device sample rates the decoder prefers, best first (frames per second).
    pub rates: &'static [u32],
    /// Lowest and highest rate of the continuous range the device takes when it reports no list (Hz).
    pub native_range_hz: (u32, u32),
    /// Where the tuner receives (Hz): the first and last frequency of the range given by its specification.
    pub tuner_hz: (f64, f64),
    /// Gain used when the person set none: this fraction of the range the driver reports (`None`: leave the driver's value).
    pub gain_fraction: Option<f64>,
    /// A sentence for the cases where the device cannot do what was asked (shown in the message).
    pub hint: &'static str,
    /// Direct sampling for HF (RTL-SDR Blog V3, T44.29): `None` for every other receiver.
    pub direct: Option<DirectSampling>,
}

/// Direct sampling of an HF receiver: the driver setting that switches the ADC input to the HF connector and the range in which it
/// is used (T44.29). Not verified on hardware (T44.28).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectSampling {
    /// The SoapySDR setting key of the driver (`direct_samp` of the RTL-SDR module).
    pub key: &'static str,
    /// The value that turns direct sampling on (`2` = the Q branch, the one the Blog V3 wires to its HF input).
    pub on_value: &'static str,
    /// The value that turns it off again (the tuner works, VHF and UHF).
    pub off_value: &'static str,
    /// Lowest and highest centre frequency (Hz) the helper accepts in this mode.
    pub range_hz: (f64, f64),
    /// Direct sampling is used below this centre frequency (Hz); at and above it the tuner works.
    pub below_hz: f64,
}

/// The families the helper knows: RTL-SDR, Airspy R2 and Mini, Airspy HF+. Other receivers have no profile and are used as the
/// driver reports them (as before T44.27).
pub const PROFILES: [DeviceProfile; 3] = [
    DeviceProfile {
        id: "rtlsdr",
        name: "RTL-SDR",
        rates: &[2_400_000, 2_560_000, 2_048_000],
        native_range_hz: (900_001, 3_200_000),
        tuner_hz: (24.0e6, 1766.0e6),
        gain_fraction: Some(0.4),
        hint: "RTL-SDR tuners (R820T and R820T2) do not receive below about 24 MHz; this dongle is not recognised as an RTL-SDR Blog V3 or V4 (those receive HF), so the helper does not set direct sampling for it",
        direct: None,
    },
    DeviceProfile {
        id: "airspy",
        name: "Airspy R2 / Mini",
        rates: &[10_000_000, 6_000_000, 3_000_000, 2_500_000],
        native_range_hz: (2_500_000, 10_000_000),
        tuner_hz: (24.0e6, 1800.0e6),
        gain_fraction: Some(0.4),
        hint: "Airspy R2 and Mini do not receive below about 24 MHz; HF needs an upconverter, which this helper does not set",
        direct: None,
    },
    DeviceProfile {
        id: "airspyhf",
        name: "Airspy HF+",
        rates: &[192_000, 384_000, 256_000, 768_000],
        native_range_hz: (192_000, 768_000),
        tuner_hz: (9.0e3, 260.0e6),
        gain_fraction: None,
        hint: "Airspy HF+ receives 9 kHz to 31 MHz and 60 to 260 MHz (not in between)",
        direct: None,
    },
];

/// The RTL-SDR Blog V3 (T44.29): the family profile plus direct sampling on the Q branch below 24 MHz. Frequencies from 0.5 MHz;
/// the range, the setting and the limits come from general knowledge of the Blog drivers and are unverified (T44.28).
pub const RTL_BLOG_V3: DeviceProfile = DeviceProfile {
    id: "rtlsdr-v3",
    name: "RTL-SDR Blog V3",
    rates: &[2_400_000, 2_560_000, 2_048_000],
    native_range_hz: (900_001, 3_200_000),
    tuner_hz: (0.5e6, 1766.0e6),
    gain_fraction: Some(0.4),
    hint: "the RTL-SDR Blog V3 receives HF (0.5 to 24 MHz) by direct sampling, which the helper switches on through the driver setting direct_samp; the module must be the one of the RTL-SDR Blog drivers",
    direct: Some(DirectSampling {
        key: "direct_samp",
        on_value: "2",
        off_value: "0",
        range_hz: (0.5e6, 24.0e6),
        below_hz: 24.0e6,
    }),
};

/// The RTL-SDR Blog V4 (T44.29): the built-in upconverter makes HF receivable from 0 Hz; the Blog driver does the shift, the helper sets
/// nothing special. Unverified (T44.28).
pub const RTL_BLOG_V4: DeviceProfile = DeviceProfile {
    id: "rtlsdr-v4",
    name: "RTL-SDR Blog V4",
    rates: &[2_400_000, 2_560_000, 2_048_000],
    native_range_hz: (900_001, 3_200_000),
    tuner_hz: (0.0, 1766.0e6),
    gain_fraction: Some(0.4),
    hint: "the RTL-SDR Blog V4 receives HF through its upconverter only with the driver of the RTL-SDR Blog (its SoapySDR module and the librtlsdr of the Blog), which reports the range from 0 Hz; a generic driver does not tune below 24 MHz",
    direct: None,
};

/// The profile of a receiver from its SoapySDR driver key (`RTLSDR`, `Airspy`, `AirspyHF`; any letter case); `None` for a
/// receiver the helper has no profile for.
pub fn profile_for(driver_key: &str) -> Option<&'static DeviceProfile> {
    let key = driver_key.trim().to_ascii_lowercase();
    PROFILES.iter().find(|p| p.id == key)
}

/// The profile of a receiver from its driver key and the identity strings the driver gives (manufacturer, product, hardware key).
/// An RTL-SDR whose strings name a Blog V3 or V4 gets the profile of that model ([`RTL_BLOG_V3`], [`RTL_BLOG_V4`]); every other
/// RTL-SDR keeps the generic one (no HF).
pub fn profile_for_device(driver_key: &str, identity: &[&str]) -> Option<&'static DeviceProfile> {
    let family = profile_for(driver_key)?;
    if family.id != "rtlsdr" {
        return Some(family);
    }
    let text = identity.join(" ").to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let blog = words.iter().any(|w| w.contains("blog"));
    if blog && words.contains(&"v4") {
        Some(&RTL_BLOG_V4)
    } else if blog && words.contains(&"v3") {
        Some(&RTL_BLOG_V3)
    } else {
        Some(family)
    }
}

/// The centre range the helper accepts for a receiver: the range of the driver, widened to the direct-sampling range of a Blog V3.
pub fn effective_center_range(profile: Option<&DeviceProfile>, driver: (f64, f64)) -> (f64, f64) {
    match profile.and_then(|p| p.direct) {
        Some(d) => (driver.0.min(d.range_hz.0), driver.1.max(d.range_hz.1)),
        None => driver,
    }
}

/// Whether a centre frequency wants direct sampling on a receiver with a profile that has it (`None`: the receiver has no direct
/// sampling, nothing to set).
pub fn wants_direct(profile: Option<&DeviceProfile>, hz: f64) -> Option<bool> {
    profile.and_then(|p| p.direct).map(|d| hz < d.below_hz)
}

/// The sample rates of a device and of the stream the helper hands on: the device runs at `device_rate`, the stream is
/// decimated by a whole factor to `out_rate`. Equal rates mean no decimation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RatePlan {
    /// The rate the device is set to (frames per second).
    pub device_rate: u32,
    /// The rate of the frames the helper delivers.
    pub out_rate: u32,
}

impl RatePlan {
    /// The decimation factor.
    pub fn ratio(&self) -> u32 {
        (self.device_rate / self.out_rate.max(1)).max(1)
    }
}

fn largest_prime(mut n: u32) -> u32 {
    let (mut p, mut largest) = (2u32, 1u32);
    while p * p <= n {
        while n.is_multiple_of(p) {
            largest = p;
            n /= p;
        }
        p += 1;
    }
    if n > 1 {
        largest = n;
    }
    largest
}

/// The rates for a requested working rate `want`. A receiver without a profile, a rate the device takes itself (in its list, or
/// inside the continuous range of its profile) and a rate above [`MAX_WORK_RATE`] are passed on as they are (`RatePlan` with equal
/// rates). Otherwise (a receiver that cannot run as slowly as asked, an RTL-SDR at 96 kS/s) the plan picks a device rate from
/// the list of the device (`offered`; empty: the rates of the profile) and an output rate that is a multiple of
/// [`WORK_RATE_STEP`] no higher than [`MAX_WORK_RATE`], a whole divisor of the device rate, as near `want` as possible, with a small
/// preference for a lower device rate (it is cheaper to decimate); on a tie the first device rate of the list wins. `Refused` when no such pair exists.
pub fn plan_rates(
    profile: Option<&DeviceProfile>,
    offered: &[u32],
    want: u32,
) -> Result<RatePlan, DeviceError> {
    let same = RatePlan {
        device_rate: want,
        out_rate: want,
    };
    let Some(p) = profile else { return Ok(same) };
    if want == 0 {
        return Err(DeviceError::Refused("sample rate 0 Hz".to_string()));
    }
    let in_range = (p.native_range_hz.0..=p.native_range_hz.1).contains(&want);
    if want > MAX_WORK_RATE
        || offered.contains(&want)
        || (offered.is_empty() && (p.rates.contains(&want) || in_range))
    {
        return Ok(same);
    }
    let from_profile: Vec<u32> = p
        .rates
        .iter()
        .copied()
        .filter(|r| offered.is_empty() || offered.contains(r))
        .collect();
    let candidates: &[u32] = if from_profile.is_empty() {
        offered
    } else {
        &from_profile
    };
    let mut best: Option<(u32, RatePlan)> = None;
    for &d in candidates.iter().filter(|&&d| d <= MAX_DECIMATED_INPUT) {
        for k in 2..=MAX_WORK_RATE / WORK_RATE_STEP {
            let out = k * WORK_RATE_STEP;
            if out < 16_000 || d % out != 0 || largest_prime(d / out) > MAX_RATIO_PRIME {
                continue;
            }
            // the distance from the wish; a lower device rate is cheaper to decimate (4 kHz of distance per MS/s)
            let cost = out.abs_diff(want) + d / 250;
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((
                    cost,
                    RatePlan {
                        device_rate: d,
                        out_rate: out,
                    },
                ));
            }
        }
    }
    best.map(|(_, plan)| plan).ok_or_else(|| {
        DeviceError::Refused(format!(
            "{}: no sample rate of the device can be brought down to {want} Hz by a whole factor",
            p.name
        ))
    })
}

/// The gain to use when the person set none: the profile's fraction of the gain range `(min, max)` the driver reports; `None`
/// when the profile has no default, the range is unusable or there is no profile.
pub fn default_gain_db(profile: Option<&DeviceProfile>, range: Option<(f64, f64)>) -> Option<f32> {
    let f = profile?.gain_fraction?;
    let (lo, hi) = range?;
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return None;
    }
    Some((lo + f * (hi - lo)) as f32)
}

/// The sentence for a refused centre frequency: what the profile knows about the range of the tuner. Empty when the
/// frequency is inside the range of the specification or there is no profile.
pub fn center_hint(profile: Option<&DeviceProfile>, hz: f64) -> String {
    match profile {
        Some(p) if hz < p.tuner_hz.0 || hz > p.tuner_hz.1 => format!(" ({})", p.hint),
        _ => String::new(),
    }
}

/// Cuts a text at a character boundary to at most `max` bytes.
pub fn cut_text(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn adc_bits_follow_the_native_format() {
        assert_eq!(adc_bits("CS16", 32767.0), Some(16));
        assert_eq!(adc_bits("CS16", 32768.0), Some(16));
        assert_eq!(adc_bits("CS12", 2047.0), Some(12));
        assert_eq!(adc_bits("CS8", 128.0), Some(8));
        assert_eq!(adc_bits("CS32", 8_388_608.0), Some(24));
        assert_eq!(adc_bits("CS32", 2_147_483_647.0), Some(32));
        assert_eq!(adc_bits("CS16", 0.0), Some(16));
        assert_eq!(adc_bits("CU8", 255.0), Some(8));
        assert_eq!(adc_bits("CF32", 1.0), None);
        assert_eq!(adc_bits("nonsense", 1.0), None);
    }

    #[test]
    fn cs16_for_a_16_bit_adc_with_its_own_full_scale() {
        let p = choose_format("CS16", 32767.0, &names(&["CS16", "CF32"])).unwrap();
        assert_eq!(p.format, StreamFormat::Cs16);
        assert!((f64::from(p.scale) - 1.0 / 32767.0).abs() < 1e-12);
        assert_eq!(p.adc_bits, Some(16));
    }

    #[test]
    fn cf32_when_the_adc_is_wider_than_16_bits_or_unknown() {
        let wide = choose_format("CS32", 2_147_483_647.0, &names(&["CS16", "CF32"])).unwrap();
        assert_eq!(wide.format, StreamFormat::Cf32);
        assert!(
            (wide.scale - 1.0).abs() < 1e-9,
            "converted stream: scale of its format"
        );
        let float = choose_format("CF32", 1.0, &names(&["CF32", "CS16"])).unwrap();
        assert_eq!(float.format, StreamFormat::Cf32);
    }

    #[test]
    fn a_converted_cs16_stream_uses_the_scale_of_the_format() {
        // a 12-bit device whose transport is CS12: SoapySDR converts, left aligned
        let p = choose_format("CS12", 2047.0, &names(&["CS16", "CF32"])).unwrap();
        assert_eq!(p.format, StreamFormat::Cs16);
        assert!((f64::from(p.scale) - 1.0 / 32768.0).abs() < 1e-12);
    }

    #[test]
    fn an_impossible_native_full_scale_is_not_used() {
        // a CS16 full scale above 32768 or below 2 cannot be right: the scale of the format is used
        for fs in [0.5, 1.0, 65535.0, 1e9, f64::NAN, f64::INFINITY] {
            let p = choose_format("CS16", fs, &names(&["CS16", "CF32"])).unwrap();
            assert_eq!(p.format, StreamFormat::Cs16, "{fs}");
            assert!(
                (f64::from(p.scale) - 1.0 / 32768.0).abs() < 1e-12,
                "{fs}: {}",
                p.scale
            );
        }
        // a 12-bit device in a CS16 container (Airspy): its own full scale
        let p = choose_format("CS16", 2048.0, &names(&["CS16", "CF32"])).unwrap();
        assert!((f64::from(p.scale) - 1.0 / 2048.0).abs() < 1e-12);
        assert_eq!(p.adc_bits, Some(12));
    }

    #[test]
    fn the_centre_range_is_always_ordered() {
        assert_eq!(center_range(&[(1e3, 2e9)]), (1e3, 2e9));
        assert_eq!(center_range(&[(1e6, 2e6), (1e3, 30e6)]), (1e3, 30e6));
        let fallback = (0.0, cw_sdr::proto::MAX_CENTER_HZ);
        assert_eq!(center_range(&[]), fallback);
        assert_eq!(
            center_range(&[(5e6, 1e6)]),
            fallback,
            "minimum above maximum"
        );
        assert_eq!(center_range(&[(f64::NAN, f64::NAN)]), fallback);
        assert_eq!(center_range(&[(0.0, f64::INFINITY)]), fallback);
        let (lo, hi) = center_range(&[(5e6, 1e6)]);
        assert!((7e6f64).clamp(lo, hi).is_finite(), "clamp does not panic");
    }

    #[test]
    fn the_format_must_be_offered() {
        let only_f = choose_format("CS16", 32767.0, &names(&["CF32"])).unwrap();
        assert_eq!(only_f.format, StreamFormat::Cf32);
        let only_s = choose_format("CF32", 1.0, &names(&["CS16"])).unwrap();
        assert_eq!(only_s.format, StreamFormat::Cs16);
        assert!(choose_format("CS16", 32767.0, &names(&["CS8"])).is_err());
        assert!(choose_format("CS16", 32767.0, &[]).is_err());
    }

    #[test]
    fn the_formats_have_their_soapy_names() {
        assert_eq!(StreamFormat::Cs16.soapy_name(), "CS16");
        assert_eq!(StreamFormat::Cf32.soapy_name(), "CF32");
    }

    #[test]
    fn labels_are_checked_and_normalised() {
        assert_eq!(validate_label("driver=sdrplay").unwrap(), "driver=sdrplay");
        assert_eq!(
            validate_label("driver = SDDC , serial=0001.A").unwrap(),
            "driver=SDDC,serial=0001.A"
        );
        assert_eq!(validate_label("type=null").unwrap(), "type=null");
        for bad in [
            "",
            "serial=1",
            "driver",
            "driver=a,driver=b",
            "driver=a b",
            "driver=a;rm",
            "driver=\u{0}",
            "driver=a,evil=1",
            "driver=",
            "driver=a,serial=1,index=2,device_id=3,hardware=h,type=t,x=1",
        ] {
            assert!(validate_label(bad).is_err(), "{bad:?}");
        }
        let long = format!("driver={}", "a".repeat(MAX_VALUE + 1));
        assert!(validate_label(&long).is_err());
        let huge = format!("driver=a,serial={}", "1".repeat(300));
        assert!(validate_label(&huge).is_err());
    }

    #[test]
    fn antenna_names_are_checked() {
        assert!(validate_antenna("RX").is_ok());
        assert!(validate_antenna("").is_err());
        assert!(validate_antenna("a\0b").is_err());
        assert!(validate_antenna(&"x".repeat(MAX_ANTENNA + 1)).is_err());
    }

    #[test]
    fn read_back_values_are_compared_with_what_was_asked() {
        assert_eq!(check_rate(2_000_000, 2_000_000.0).unwrap(), 2_000_000);
        assert_eq!(check_rate(2_000_000, 2_000_000.3).unwrap(), 2_000_000);
        assert!(check_rate(1_500_000, 2_000_000.0).is_err());
        assert!(check_rate(1_000_000, f64::NAN).is_err());
        assert!(check_rate(1_000_000, 0.0).is_err());
        assert!((check_center(7.01e6, 7_010_000.4).unwrap() - 7.01e6).abs() < 1.0);
        assert!(check_center(7.01e6, 7.2e6).is_err());
        assert!(check_center(7.01e6, f64::INFINITY).is_err());
    }

    #[test]
    fn bias_values_are_read_in_the_usual_spellings() {
        for on in ["true", "TRUE", " 1 ", "on", "Yes"] {
            assert!(bias_is_on(on), "{on}");
        }
        for off in ["false", "0", "off", "", "no"] {
            assert!(!bias_is_on(off), "{off}");
        }
        assert!(BIAS_KEYS.contains(&"biasT_ctrl"), "the SDRplay key");
        for off in ["false", "FALSE", " 0 ", "off", "No", "disabled"] {
            assert!(bias_is_off(off), "{off}");
        }
        // only a clear "off" is off: nothing read, or a value nobody knows, is not
        for unsure in ["", "  ", "2", "auto", "true", "1", "unknown"] {
            assert!(!bias_is_off(unsure), "{unsure:?}");
        }
    }

    #[test]
    fn discrete_rates_come_from_point_ranges_only() {
        let pts = [(2e6, 2e6, 0.0), (1e6, 1e6, 0.0), (1e6, 1e6, 0.0)];
        assert_eq!(discrete_rates(&pts), vec![1_000_000, 2_000_000]);
        assert!(discrete_rates(&[(1e6, 1e6, 0.0), (2e6, 8e6, 1.0)]).is_empty());
        assert!(discrete_rates(&[]).is_empty());
        assert!(discrete_rates(&[(1e6, f64::NAN, 0.0)]).is_empty());
    }

    #[test]
    fn profiles_are_found_by_the_driver_key_in_any_letter_case() {
        assert_eq!(profile_for("RTLSDR").map(|p| p.id), Some("rtlsdr"));
        assert_eq!(profile_for("Airspy").map(|p| p.id), Some("airspy"));
        assert_eq!(profile_for("AirspyHF").map(|p| p.id), Some("airspyhf"));
        assert_eq!(profile_for("SDRplay"), None);
        assert_eq!(profile_for("SDDC"), None);
        assert_eq!(profile_for(""), None);
        for p in PROFILES.iter().chain([&RTL_BLOG_V3, &RTL_BLOG_V4]) {
            assert!(
                p.tuner_hz.0 < p.tuner_hz.1 && !p.rates.is_empty(),
                "{}",
                p.id
            );
            assert!(p.native_range_hz.0 <= p.native_range_hz.1, "{}", p.id);
        }
    }

    #[test]
    fn a_device_without_a_profile_is_passed_through() {
        let p = plan_rates(None, &[2_000_000], 96_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate, p.ratio()), (96_000, 96_000, 1));
    }

    #[test]
    fn an_rtl_sdr_is_decimated_from_2_4_ms_to_the_working_rates() {
        let rtl = profile_for("RTLSDR");
        // a continuous range: no list
        let p = plan_rates(rtl, &[], 96_000).unwrap();
        assert_eq!(
            (p.device_rate, p.out_rate, p.ratio()),
            (2_400_000, 96_000, 25)
        );
        let p = plan_rates(rtl, &[], 192_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (2_400_000, 200_000));
        let p = plan_rates(rtl, &[], 384_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (2_560_000, 320_000));
        // a rate the device takes itself stays as it is
        let p = plan_rates(rtl, &[], 2_400_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (2_400_000, 2_400_000));
        assert!(plan_rates(rtl, &[], 0).is_err());
    }

    #[test]
    fn an_airspy_uses_the_rates_it_offers() {
        let a = profile_for("Airspy");
        // R2: 2.5 and 10 MS/s; 2.5 MS/s has no whole divisor that is a multiple of 8 kHz, so 10 MS/s
        let p = plan_rates(a, &[2_500_000, 10_000_000], 96_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (10_000_000, 80_000));
        let p = plan_rates(a, &[2_500_000, 10_000_000], 192_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (10_000_000, 200_000));
        // Mini: 3 and 6 MS/s
        let p = plan_rates(a, &[3_000_000, 6_000_000], 96_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (3_000_000, 120_000));
        let p = plan_rates(a, &[3_000_000, 6_000_000], 384_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate), (6_000_000, 240_000));
        // the device rate itself
        let p = plan_rates(a, &[3_000_000, 6_000_000], 6_000_000).unwrap();
        assert_eq!(p.ratio(), 1);
    }

    #[test]
    fn an_airspy_hf_plus_needs_no_decimation_at_192_and_384_khz() {
        let h = profile_for("AirspyHF");
        let offered = [192_000, 256_000, 384_000, 768_000];
        for want in [192_000, 384_000] {
            let p = plan_rates(h, &offered, want).unwrap();
            assert_eq!((p.device_rate, p.out_rate), (want, want));
        }
        let p = plan_rates(h, &offered, 96_000).unwrap();
        assert_eq!((p.device_rate, p.out_rate, p.ratio()), (192_000, 96_000, 2));
    }

    #[test]
    fn planned_rates_always_fit_the_decoders() {
        for id in ["RTLSDR", "Airspy", "AirspyHF"] {
            let p = profile_for(id);
            for want in [96_000, 192_000, 384_000] {
                let plan = plan_rates(p, &[], want).unwrap();
                assert!(plan.out_rate <= MAX_WORK_RATE, "{id} {want}");
                if plan.ratio() > 1 {
                    assert_eq!(plan.out_rate % WORK_RATE_STEP, 0, "{id} {want}");
                    assert_eq!(plan.device_rate % plan.out_rate, 0, "{id} {want}");
                }
            }
        }
        // a rate above the working rates is left to the driver
        let p = plan_rates(profile_for("RTLSDR"), &[], 3_000_000).unwrap();
        assert_eq!(p.ratio(), 1);
        // nothing fits
        assert!(plan_rates(profile_for("Airspy"), &[2_500_000], 96_000).is_err());
    }

    #[test]
    fn the_default_gain_is_a_share_of_the_reported_range() {
        let rtl = profile_for("RTLSDR");
        let g = default_gain_db(rtl, Some((0.0, 50.0))).unwrap();
        assert!((g - 20.0).abs() < 1e-4);
        assert_eq!(default_gain_db(rtl, None), None);
        assert_eq!(default_gain_db(rtl, Some((5.0, 5.0))), None);
        assert_eq!(default_gain_db(rtl, Some((f64::NAN, 5.0))), None);
        assert_eq!(default_gain_db(None, Some((0.0, 50.0))), None);
        assert_eq!(
            default_gain_db(profile_for("AirspyHF"), Some((0.0, 50.0))),
            None
        );
    }

    #[test]
    fn the_centre_hint_appears_only_outside_the_tuner_range() {
        let rtl = profile_for("RTLSDR");
        assert!(center_hint(rtl, 7.03e6).contains("24 MHz"));
        assert_eq!(center_hint(rtl, 144.05e6), "");
        assert_eq!(center_hint(None, 7.03e6), "");
    }

    #[test]
    fn blog_v3_and_v4_are_told_from_the_identity_strings() {
        let id = |p: Option<&DeviceProfile>| p.map(|p| p.id);
        assert_eq!(
            id(profile_for_device("RTLSDR", &["RTLSDRBlog", "Blog V3"])),
            Some("rtlsdr-v3")
        );
        assert_eq!(
            id(profile_for_device("rtlsdr", &["RTLSDRBlog", "Blog V4"])),
            Some("rtlsdr-v4")
        );
        assert_eq!(
            id(profile_for_device(
                "RTLSDR",
                &["", "RTL-SDR Blog V4 :: 00000001"]
            )),
            Some("rtlsdr-v4")
        );
        assert_eq!(
            id(profile_for_device("RTLSDR", &["Realtek", "RTL2838UHIDIR"])),
            Some("rtlsdr")
        );
        assert_eq!(
            id(profile_for_device("RTLSDR", &["Generic", "RTL2832U V3"])),
            Some("rtlsdr")
        );
        assert_eq!(
            id(profile_for_device("RTLSDR", &["Nooelec", "NESDR SMArt v4"])),
            Some("rtlsdr")
        );
        assert_eq!(
            id(profile_for_device("Airspy", &["Blog V3"])),
            Some("airspy")
        );
        assert_eq!(id(profile_for_device("SDRplay", &["Blog V3"])), None);
    }

    #[test]
    fn only_the_v3_uses_direct_sampling_and_below_24_mhz() {
        assert_eq!(wants_direct(Some(&RTL_BLOG_V3), 7.03e6), Some(true));
        assert_eq!(wants_direct(Some(&RTL_BLOG_V3), 23.99e6), Some(true));
        assert_eq!(wants_direct(Some(&RTL_BLOG_V3), 24.0e6), Some(false));
        assert_eq!(wants_direct(Some(&RTL_BLOG_V3), 145.05e6), Some(false));
        assert_eq!(wants_direct(Some(&RTL_BLOG_V4), 7.03e6), None);
        assert_eq!(wants_direct(profile_for("RTLSDR"), 7.03e6), None);
        assert_eq!(wants_direct(None, 7.03e6), None);
    }

    #[test]
    fn the_centre_range_is_widened_for_the_v3_only() {
        let drv = (24e6, 1766e6);
        assert_eq!(
            effective_center_range(Some(&RTL_BLOG_V3), drv),
            (0.5e6, 1766e6)
        );
        assert_eq!(effective_center_range(Some(&RTL_BLOG_V4), drv), drv);
        assert_eq!(effective_center_range(profile_for("RTLSDR"), drv), drv);
        assert_eq!(effective_center_range(None, drv), drv);
        // a driver that already reports a wider range keeps it
        assert_eq!(
            effective_center_range(Some(&RTL_BLOG_V3), (0.0, 1766e6)),
            (0.0, 1766e6)
        );
        assert!(center_hint(Some(&RTL_BLOG_V3), 0.1e6).contains("direct sampling"));
        assert_eq!(center_hint(Some(&RTL_BLOG_V3), 7.03e6), "");
        assert_eq!(center_hint(Some(&RTL_BLOG_V4), 7.03e6), "");
        assert!(center_hint(Some(&RTL_BLOG_V4), -1.0).contains("Blog"));
    }

    #[test]
    fn the_largest_prime_of_a_ratio() {
        assert_eq!(largest_prime(1), 1);
        assert_eq!(largest_prime(300), 5);
        assert_eq!(largest_prime(2 * 67), 67);
        assert_eq!(largest_prime(1250), 5);
    }

    #[test]
    fn text_is_cut_on_a_character_boundary() {
        assert_eq!(cut_text("abc", 10), "abc");
        assert_eq!(cut_text("aé", 2), "a");
        assert_eq!(cut_text("abcdef", 3), "abc");
    }
}
