use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusFlags {
    pub hold: bool,
    pub relative: bool,
    pub auto_range: bool,
    pub low_battery: bool,
    pub high_voltage: bool,
    pub max: bool,
    pub min: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub mode: u8,
    pub mode_name: String,
    pub range: u8,
    pub display: String,
    pub value: Option<f64>,
    pub unit: String,
    pub flags: StatusFlags,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Reading(Reading),
    Identity(String),
    Ack,
}

pub fn encode_command(command: u8) -> [u8; 65] {
    let mut report = [0; 65];
    report[1..6].copy_from_slice(&[6, 0xab, 0xcd, 3, command]);
    let checksum = 0xab_u16 + 0xcd + 3 + u16::from(command);
    report[6..8].copy_from_slice(&checksum.to_be_bytes());
    report
}

pub fn decode_report(report: &[u8]) -> Result<Response, String> {
    let length = usize::from(*report.first().ok_or("Empty HID report")?);
    if !(5..=63).contains(&length) {
        return Err(format!("Invalid cable frame length: {length}"));
    }
    if report.len() < length + 1 {
        return Err("Truncated HID report".into());
    }
    let frame = &report[1..=length];
    if frame[..2] != [0xab, 0xcd] {
        return Err("Invalid UNI-T frame header".into());
    }
    if usize::from(frame[2]) + 3 != frame.len() {
        return Err("Inconsistent UNI-T frame length".into());
    }
    let end = frame.len() - 2;
    let received = u16::from_be_bytes([frame[end], frame[end + 1]]);
    let expected: u16 = frame[..end].iter().map(|&b| u16::from(b)).sum();
    if received != expected {
        return Err(format!(
            "Checksum mismatch: {expected:04x} / {received:04x}"
        ));
    }
    let p = &frame[3..end];
    match frame[2] {
        0x10 => parse_reading(p).map(Response::Reading),
        0x08 if p.iter().all(u8::is_ascii_graphic) => Ok(Response::Identity(
            String::from_utf8(p.to_vec()).map_err(|_| "Invalid meter identity")?,
        )),
        0x04 if p == [0xff, 0] => Ok(Response::Ack),
        0x04 => Err("Meter rejected the command".into()),
        _ => Err("Unrecognized meter response".into()),
    }
}

fn parse_reading(p: &[u8]) -> Result<Reading, String> {
    let mode = p[0];
    let range = p[1]
        .checked_sub(b'0')
        .filter(|r| *r <= 9)
        .ok_or("Invalid range encoding")?;
    let (mode_name, unit) = mode_info(mode, range)?;
    let (display, value) = parse_display(&p[2..9])?;
    Ok(Reading {
        mode,
        mode_name: mode_name.into(),
        range,
        display,
        value,
        unit: unit.into(),
        flags: StatusFlags {
            hold: p[11] & 2 != 0,
            relative: p[11] & 1 != 0,
            auto_range: p[12] & 4 == 0,
            low_battery: p[12] & 2 != 0,
            high_voltage: p[12] & 1 != 0,
            max: p[11] & 8 != 0,
            min: p[11] & 4 != 0,
        },
    })
}

pub fn mode_info(mode: u8, range: u8) -> Result<(&'static str, &'static str), String> {
    let name = match mode {
        0 | 1 => "AC voltage",
        2 | 3 => "DC voltage",
        4 => "Frequency",
        5 => "Duty cycle",
        6 => "Resistance",
        7 => "Continuity",
        8 => "Diode",
        9 => "Capacitance",
        10 | 11 => "Temperature",
        12 | 14 | 16 => "DC current",
        13 | 15 | 17 => "AC current",
        _ => return Err(format!("Unsupported measurement mode: 0x{mode:02x}")),
    };
    let unit = match (mode, range) {
        (0 | 2, 0..=3) => "V",
        (1 | 3, 0..=1) => "mV",
        (4, 0..=1) => "Hz",
        (4, 2..=4) => "kHz",
        (4, 5) => "MHz",
        (5, 0) => "%",
        (6, 0) | (7, 0) => "Ω",
        (6, 1..=3) => "kΩ",
        (6, 4..=5) => "MΩ",
        (8, 0) => "V",
        (9, 0..=1) => "nF",
        (9, 2..=4) => "µF",
        (9, 5..=6) => "mF",
        (10, 0..=1) => "°C",
        (11, 0..=1) => "°F",
        (12 | 13, 0..=1) => "µA",
        (14 | 15, 0..=1) => "mA",
        (16 | 17, 0..=1) => "A",
        _ => return Err(format!("Unsupported range {range} for {name}")),
    };
    Ok((name, unit))
}

pub fn range_label(mode: u8, range: u8) -> Option<&'static str> {
    let ranges: &[&str] = match mode {
        0 | 2 => &["6 V", "60 V", "600 V", "1000 V"],
        1 | 3 => &["60 mV", "600 mV"],
        4 => &[
            "99.99 Hz",
            "999.9 Hz",
            "9.999 kHz",
            "99.99 kHz",
            "999.9 kHz",
            "9.999 MHz",
        ],
        5 => &["100 %"],
        6 => &["600 Ω", "6 kΩ", "60 kΩ", "600 kΩ", "6 MΩ", "60 MΩ"],
        7 => &["600 Ω"],
        8 => &["3 V"],
        9 => &[
            "60 nF", "600 nF", "6 µF", "60 µF", "600 µF", "6 mF", "60 mF",
        ],
        10 => &["−40…300 °C", "300…1000 °C"],
        11 => &["−40…572 °F", "572…1832 °F"],
        12 | 13 => &["600 µA", "6000 µA"],
        14 | 15 => &["60 mA", "600 mA"],
        16 | 17 => &["6 A", "10 A"],
        _ => return None,
    };
    ranges.get(range as usize).copied()
}

fn parse_display(bytes: &[u8]) -> Result<(String, Option<f64>), String> {
    if !bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return Err("Invalid measurement display".into());
    }
    let display = std::str::from_utf8(bytes)
        .map_err(|_| "Invalid display encoding")?
        .trim()
        .to_owned();
    let compact = if let Some(rest) = display.strip_prefix(['+', '-']) {
        format!("{}{}", &display[..1], rest.trim_start())
    } else {
        display.clone()
    };
    if compact.contains(' ') {
        return Err(format!("Invalid measurement: {display}"));
    }
    let overload = compact
        .trim_start_matches(['+', '-'])
        .replace('.', "")
        .to_ascii_uppercase();
    if overload == "OL" || overload == "0L" {
        return Ok((display, None));
    }
    if !compact
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-'))
    {
        return Err(format!("Invalid measurement: {display}"));
    }
    let value = compact
        .parse::<f64>()
        .map_err(|_| format!("Invalid measurement: {display}"))?;
    if !value.is_finite() {
        return Err("Non-finite measurement".into());
    }
    Ok((compact, Some(value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    const CAPTURED: [u8; 20] = [
        0x13, 0xab, 0xcd, 0x10, 0, 0x30, 0x20, 0x20, 0x30, 0x2e, 0x30, 0x30, 0x36, 0, 0, 0x30,
        0x30, 0x30, 3, 0x7c,
    ];
    fn report(mode: u8, range: u8, display: &str, flags: [u8; 3]) -> Vec<u8> {
        let mut f = vec![0xab, 0xcd, 0x10, mode, b'0' + range];
        f.extend_from_slice(format!("{display:>7}").as_bytes());
        f.extend_from_slice(&[0, 0]);
        f.extend_from_slice(&flags);
        let sum: u16 = f.iter().map(|&b| u16::from(b)).sum();
        f.extend_from_slice(&sum.to_be_bytes());
        let mut r = vec![f.len() as u8];
        r.extend(f);
        r
    }
    fn reading(report: &[u8]) -> Reading {
        match decode_report(report).unwrap() {
            Response::Reading(r) => r,
            _ => panic!("Expected reading"),
        }
    }
    #[test]
    fn captured_reading_and_identity() {
        let r = reading(&CAPTURED);
        assert_eq!(r.display, "0.006");
        assert_eq!(r.unit, "V");
        assert_eq!(r.value, Some(0.006));
        assert!(r.flags.auto_range);
        assert_eq!(
            decode_report(&[
                11, 0xab, 0xcd, 8, b'U', b'T', b'6', b'1', b'B', b'+', 2, 0xfd
            ]),
            Ok(Response::Identity("UT61B+".into()))
        );
        assert_eq!(
            decode_report(&[7, 0xab, 0xcd, 4, 0xff, 0, 2, 0x7b]),
            Ok(Response::Ack)
        );
    }
    #[test]
    fn query_encoding() {
        let q = encode_command(0x5e);
        assert_eq!(&q[..8], &[0, 6, 0xab, 0xcd, 3, 0x5e, 1, 0xd9]);
        assert!(q[8..].iter().all(|&b| b == 0));
    }
    #[test]
    fn display_padding_cannot_merge_separate_digits() {
        assert_eq!(parse_display(b"- 0.123").unwrap().1, Some(-0.123));
        assert!(parse_display(b" 1 2.34").is_err());
    }
    #[test]
    fn rejects_corrupt_and_truncated_frames() {
        for n in 0..CAPTURED.len() {
            assert!(decode_report(&CAPTURED[..n]).is_err());
        }
        for i in [0, 1, 3, 19] {
            let mut r = CAPTURED;
            r[i] ^= 1;
            assert!(decode_report(&r).is_err());
        }
    }
    #[test]
    fn all_model_ranges_have_consistent_units() {
        for mode in 0..18 {
            for range in 0..10 {
                if range_label(mode, range).is_some() {
                    assert!(mode_info(mode, range).is_ok());
                }
            }
        }
        for (m, r, u) in [
            (1, 1, "mV"),
            (3, 1, "mV"),
            (6, 4, "MΩ"),
            (9, 6, "mF"),
            (4, 5, "MHz"),
            (12, 1, "µA"),
            (17, 0, "A"),
            (10, 1, "°C"),
        ] {
            let v = reading(&report(m, r, "1.234", [0x30; 3]));
            assert_eq!(v.unit, u);
            assert_eq!(v.value, Some(1.234));
        }
        for (m, r) in [(0, 4), (1, 2), (4, 6), (6, 6), (9, 7), (12, 2), (255, 0)] {
            assert!(decode_report(&report(m, r, "1", [0x30; 3])).is_err());
        }
    }
    #[test]
    fn overload_is_not_zero() {
        for s in ["OL", "OL.", ".OL", "O.L", "-OL", "0.L"] {
            assert_eq!(reading(&report(6, 0, s, [0x30; 3])).value, None);
        }
        assert_eq!(
            reading(&report(2, 0, "- 0.123", [0x30; 3])).value,
            Some(-0.123)
        );
        for s in ["", "NaN", "inf", "1.2.3"] {
            assert!(decode_report(&report(2, 0, s, [0x30; 3])).is_err());
        }
    }
    #[test]
    fn flags_are_decoded_independently() {
        let f = reading(&report(0, 0, "1", [0x3f, 0x37, 0x30])).flags;
        assert!(f.hold && f.relative && f.low_battery && f.high_voltage && f.max && f.min);
        assert!(!f.auto_range);
        let f = reading(&CAPTURED).flags;
        assert!(!f.hold && !f.relative && !f.low_battery && !f.high_voltage && !f.max && !f.min);
    }
}
