use crate::protocol::{Reading, StatusFlags, mode_info};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
};

const MAX_SAMPLES: usize = 1_000_000;
const MAX_CSV_BYTES: u64 = 128 * 1024 * 1024;
const HEADERS: [&str; 17] = [
    "timestamp_ms",
    "elapsed_s",
    "connection",
    "sequence",
    "mode",
    "mode_name",
    "range",
    "display",
    "value",
    "unit",
    "hold",
    "relative",
    "auto_range",
    "low_battery",
    "high_voltage",
    "max",
    "min",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub elapsed_s: f64,
    pub unix_ms: u64,
    pub connection: u64,
    pub sequence: u64,
    pub reading: Reading,
}

impl Sample {
    pub fn same_segment(&self, other: &Self) -> bool {
        self.connection == other.connection
            && self.reading.mode == other.reading.mode
            && self.reading.unit == other.reading.unit
            && self.reading.flags.relative == other.reading.flags.relative
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Statistics {
    pub count: u64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
}

impl Statistics {
    pub fn push(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        if self.count == 0 {
            *self = Self {
                count: 1,
                min: value,
                max: value,
                mean: value,
            };
            return;
        }
        self.count += 1;
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        let weight = 1.0 / self.count as f64;
        self.mean = self.mean * (1.0 - weight) + value * weight;
    }
}

#[derive(Serialize, Deserialize)]
struct CsvRow {
    timestamp_ms: u64,
    elapsed_s: f64,
    connection: u64,
    sequence: u64,
    mode: u8,
    mode_name: String,
    range: u8,
    display: String,
    value: Option<f64>,
    unit: String,
    hold: bool,
    relative: bool,
    auto_range: bool,
    low_battery: bool,
    high_voltage: bool,
    max: bool,
    min: bool,
}

impl From<&Sample> for CsvRow {
    fn from(s: &Sample) -> Self {
        let r = &s.reading;
        Self {
            timestamp_ms: s.unix_ms,
            elapsed_s: s.elapsed_s,
            connection: s.connection,
            sequence: s.sequence,
            mode: r.mode,
            mode_name: r.mode_name.clone(),
            range: r.range,
            display: r.display.clone(),
            value: r.value,
            unit: r.unit.clone(),
            hold: r.flags.hold,
            relative: r.flags.relative,
            auto_range: r.flags.auto_range,
            low_battery: r.flags.low_battery,
            high_voltage: r.flags.high_voltage,
            max: r.flags.max,
            min: r.flags.min,
        }
    }
}

impl From<CsvRow> for Sample {
    fn from(r: CsvRow) -> Self {
        Self {
            elapsed_s: r.elapsed_s,
            unix_ms: r.timestamp_ms,
            connection: r.connection,
            sequence: r.sequence,
            reading: Reading {
                mode: r.mode,
                mode_name: r.mode_name,
                range: r.range,
                display: r.display,
                value: r.value,
                unit: r.unit,
                flags: StatusFlags {
                    hold: r.hold,
                    relative: r.relative,
                    auto_range: r.auto_range,
                    low_battery: r.low_battery,
                    high_voltage: r.high_voltage,
                    max: r.max,
                    min: r.min,
                },
            },
        }
    }
}

fn validate(sample: &Sample, previous: Option<(f64, u64, u64)>) -> Result<(), String> {
    if !sample.elapsed_s.is_finite() || sample.elapsed_s < 0.0 {
        return Err("Elapsed time must be finite and nonnegative".into());
    }
    if sample.reading.value.is_some_and(|v| !v.is_finite()) {
        return Err("Measurement must be finite or empty for an unavailable reading".into());
    }
    for (name, text, limit) in [
        ("mode name", sample.reading.mode_name.as_str(), 96),
        ("display", sample.reading.display.as_str(), 64),
        ("unit", sample.reading.unit.as_str(), 32),
    ] {
        if text.len() > limit || text.chars().any(char::is_control) {
            return Err(format!("Invalid {name}"));
        }
    }
    let (name, unit) = mode_info(sample.reading.mode, sample.reading.range)?;
    if sample.reading.mode_name != name || sample.reading.unit != unit {
        return Err("Measurement mode, range, and units do not agree".into());
    }
    if sample.connection == 0 || sample.sequence == 0 {
        return Err("Connection and sequence numbers must be positive".into());
    }
    if previous.is_some_and(|(elapsed, connection, sequence)| {
        sample.elapsed_s < elapsed || sample.connection < connection || sample.sequence <= sequence
    }) {
        return Err("Samples must be in chronological order".into());
    }
    Ok(())
}

pub struct Recorder {
    writer: csv::Writer<File>,
    previous: Option<(f64, u64, u64)>,
    pub count: u64,
    pub path: PathBuf,
}

impl Recorder {
    pub fn create(path: &Path) -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
        let mut writer = csv::WriterBuilder::new()
            .has_headers(false)
            .from_writer(file);
        writer
            .write_record(HEADERS)
            .map_err(|e| format!("Cannot write CSV header: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("Cannot flush CSV header: {e}"))?;
        Ok(Self {
            writer,
            previous: None,
            count: 0,
            path: path.to_owned(),
        })
    }
    pub fn push(&mut self, sample: &Sample) -> Result<(), String> {
        validate(sample, self.previous)?;
        self.writer
            .serialize(CsvRow::from(sample))
            .map_err(|e| format!("Cannot write sample: {e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("Cannot flush recording: {e}"))?;
        self.previous = Some((sample.elapsed_s, sample.connection, sample.sequence));
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self) -> Result<(), String> {
        self.writer
            .flush()
            .map_err(|e| format!("Cannot finish recording: {e}"))?;
        self.writer
            .get_ref()
            .sync_all()
            .map_err(|e| format!("Cannot save recording: {e}"))
    }
}

pub fn export_csv<'a>(
    path: &Path,
    samples: impl Iterator<Item = &'a Sample>,
) -> Result<usize, String> {
    let mut recorder = Recorder::create(path)?;
    for sample in samples {
        recorder.push(sample)?;
    }
    let count = recorder.count as usize;
    recorder.finish()?;
    Ok(count)
}

pub fn load_csv(path: &Path) -> Result<Vec<Sample>, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|e| format!("Cannot inspect recording: {e}"))?;
    if !metadata.is_file() || metadata.len() > MAX_CSV_BYTES {
        return Err("Recording must be a regular file no larger than 128 MiB".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_CSV_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read recording: {e}"))?;
    if bytes.len() as u64 > MAX_CSV_BYTES {
        return Err("Recording exceeds 128 MiB".into());
    }
    let mut reader = csv::ReaderBuilder::new().from_reader(bytes.as_slice());
    if !reader
        .headers()
        .map_err(|e| format!("Invalid CSV header: {e}"))?
        .iter()
        .eq(HEADERS)
    {
        return Err("CSV columns do not match the recording format".into());
    }
    let mut samples = Vec::new();
    let mut previous = None;
    for (index, row) in reader.deserialize::<CsvRow>().enumerate() {
        if index >= MAX_SAMPLES {
            return Err(format!("Recording exceeds {MAX_SAMPLES} samples"));
        }
        let sample = Sample::from(row.map_err(|e| format!("Invalid sample {}: {e}", index + 1))?);
        validate(&sample, previous).map_err(|e| format!("Invalid sample {}: {e}", index + 1))?;
        previous = Some((sample.elapsed_s, sample.connection, sample.sequence));
        samples.push(sample);
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target/test-data")
                .join(format!(
                    "session-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self) -> PathBuf {
            self.0.join("recording.csv")
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn sample(t: f64, value: Option<f64>) -> Sample {
        Sample {
            elapsed_s: t,
            unix_ms: 1_700_000_000_000 + (t * 1000.0) as u64,
            connection: 1,
            sequence: (t * 1000.0) as u64 + 1,
            reading: Reading {
                mode: 0,
                mode_name: "AC voltage".into(),
                range: 0,
                display: value.map_or_else(|| "OL".into(), |v| format!("{v:.3}")),
                value,
                unit: "V".into(),
                flags: StatusFlags {
                    hold: true,
                    relative: false,
                    auto_range: true,
                    low_battery: false,
                    high_voltage: true,
                    max: false,
                    min: true,
                },
            },
        }
    }
    #[test]
    fn csv_roundtrip_preserves_overload_and_flags() {
        let dir = TestDir::new();
        let original = [sample(0.0, Some(-0.006)), sample(0.5, None)];
        assert_eq!(export_csv(&dir.file(), original.iter()).unwrap(), 2);
        assert_eq!(
            serde_json::to_value(load_csv(&dir.file()).unwrap()).unwrap(),
            serde_json::to_value(original).unwrap()
        );
    }
    #[test]
    fn existing_files_are_protected() {
        let dir = TestDir::new();
        fs::write(dir.file(), "keep").unwrap();
        assert!(Recorder::create(&dir.file()).is_err());
        assert_eq!(fs::read_to_string(dir.file()).unwrap(), "keep");
    }
    #[test]
    fn recording_is_readable_before_close() {
        let dir = TestDir::new();
        let mut r = Recorder::create(&dir.file()).unwrap();
        r.push(&sample(0.0, Some(1.25))).unwrap();
        assert_eq!(load_csv(&dir.file()).unwrap().len(), 1);
        r.finish().unwrap();
    }
    #[test]
    fn rejects_invalid_numbers_and_reversed_elapsed_time() {
        let dir = TestDir::new();
        let mut r = Recorder::create(&dir.file()).unwrap();
        assert!(r.push(&sample(0.0, Some(f64::NAN))).is_err());
        r.push(&sample(2.0, Some(1.0))).unwrap();
        assert!(r.push(&sample(1.0, Some(1.0))).is_err());
        let csv = format!(
            "{}\n1000,0,1,1,0,AC voltage,0,1.000,NaN,V,false,false,true,false,false,false,false\n",
            HEADERS.join(",")
        );
        let invalid = dir.0.join("invalid.csv");
        fs::write(&invalid, csv).unwrap();
        assert!(load_csv(&invalid).is_err());
    }
    #[test]
    fn permits_wall_clock_corrections() {
        let dir = TestDir::new();
        let mut r = Recorder::create(&dir.file()).unwrap();
        r.push(&sample(0.0, Some(1.0))).unwrap();
        let mut adjusted = sample(1.0, Some(2.0));
        adjusted.unix_ms -= 5000;
        r.push(&adjusted).unwrap();
        r.finish().unwrap();
        assert_eq!(load_csv(&dir.file()).unwrap().len(), 2);
    }
    #[test]
    fn rejects_inconsistent_units_and_duplicate_sequence() {
        let dir = TestDir::new();
        let mut r = Recorder::create(&dir.file()).unwrap();
        let mut s = sample(0.0, Some(1.0));
        s.reading.unit = "mV".into();
        assert!(r.push(&s).is_err());
        s.reading.unit = "V".into();
        r.push(&s).unwrap();
        s.elapsed_s = 1.0;
        assert!(r.push(&s).is_err());
        s.sequence += 1;
        s.connection += 1;
        r.push(&s).unwrap();
    }
    #[test]
    fn statistics_ignore_nonfinite_values() {
        let mut s = Statistics::default();
        for v in [1.0, 2.0, 3.0, f64::NAN, f64::INFINITY] {
            s.push(v);
        }
        assert_eq!(s.count, 3);
        assert_eq!((s.min, s.max, s.mean), (1.0, 3.0, 2.0));
    }
}
