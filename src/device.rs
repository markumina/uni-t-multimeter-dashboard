use crate::{
    protocol::{Reading, Response, StatusFlags, decode_report, encode_command},
    session::{Recorder, Sample, Statistics},
};
use hidapi::{HidApi, HidDevice};
use std::{
    collections::VecDeque,
    ffi::CString,
    mem::discriminant,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const VID: u16 = 0x1a86;
const PID: u16 = 0xe429;
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub path: String,
    pub serial: String,
    pub label: String,
}
pub enum Command {
    Scan,
    Connect(Option<String>),
    Disconnect,
    Demo,
    SetInterval(u64),
    StartRecording(PathBuf),
    StopRecording,
    MeterCommand(u8),
    Shutdown,
}
pub enum Event {
    Devices(Vec<DeviceInfo>),
    Status {
        connected: bool,
        demo: bool,
        model: String,
        detail: String,
    },
    Sample {
        sample: Sample,
        stats: Statistics,
        acquired: Instant,
        segment_started: f64,
    },
    Recording {
        path: PathBuf,
        count: u64,
    },
    RecordingStopped,
    Error(String),
}

pub fn enumerate() -> Result<Vec<DeviceInfo>, String> {
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let mut devices: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == VID && d.product_id() == PID)
        .map(|d| DeviceInfo {
            path: d.path().to_string_lossy().into_owned(),
            serial: d.serial_number().unwrap_or_default().to_owned(),
            label: "UNI-T USB cable".into(),
        })
        .collect();
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(devices)
}

enum Expected {
    Identity,
    Reading,
    Ack,
}
fn transact(device: &HidDevice, command: u8, expected: Expected) -> Result<Response, String> {
    let report = encode_command(command);
    let written = device.write(&report).map_err(|e| e.to_string())?;
    if written != report.len() {
        return Err(format!("Incomplete USB write: {written} bytes"));
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut last_error = None;
    let mut buffer = [0; 256];
    while Instant::now() < deadline {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 500) as i32;
        let count = device
            .read_timeout(&mut buffer, timeout)
            .map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        match decode_report(&buffer[..count]) {
            Ok(response)
                if matches!(
                    (&expected, &response),
                    (Expected::Identity, Response::Identity(_))
                        | (Expected::Reading, Response::Reading(_))
                        | (Expected::Ack, Response::Ack)
                ) =>
            {
                return Ok(response);
            }
            Ok(_) => {}
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        "The meter did not respond. Check power and USB transmission mode.".into()
    }))
}

fn select_device<'a>(
    devices: &'a [DeviceInfo],
    preferred: Option<&str>,
    bound: Option<&DeviceInfo>,
) -> Result<&'a DeviceInfo, String> {
    let candidates: Vec<_> = devices
        .iter()
        .filter(|d| {
            if let Some(bound) = bound {
                if bound.serial.is_empty() {
                    d.path == bound.path
                } else {
                    d.serial == bound.serial
                }
            } else {
                preferred.is_none_or(|path| d.path == path)
            }
        })
        .collect();
    match candidates.as_slice() {
        [selected] => Ok(selected),
        [] if bound.is_some() => Err("Waiting for the original USB cable to reconnect".into()),
        [] if preferred.is_some() => Err("Selected USB cable is unavailable".into()),
        [] => Err("No UNI-T USB cable found".into()),
        _ => Err("Select a cable in Connection settings; cable identity is ambiguous".into()),
    }
}

fn open_meter(
    preferred: Option<&str>,
    bound: Option<&DeviceInfo>,
) -> Result<(HidDevice, DeviceInfo), String> {
    let devices = enumerate()?;
    let selected = select_device(&devices, preferred, bound)?;
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let path = CString::new(selected.path.as_bytes()).map_err(|e| e.to_string())?;
    let device = api.open_path(&path).map_err(|e| {
        format!("Cannot open the cable: {e}. Check device permissions in Connection settings.")
    })?;
    let _ = transact(&device, 0x5f, Expected::Ack);
    match transact(&device, 0x30, Expected::Identity)? {
        Response::Identity(model) if model == "UT61B+" => Ok((device, selected.clone())),
        Response::Identity(model) => Err(format!(
            "Unsupported meter: {model}. This release supports UT61B+."
        )),
        _ => Err("Could not identify the meter".into()),
    }
}

fn read_meter(device: &HidDevice) -> Result<Reading, String> {
    match transact(device, 0x5e, Expected::Reading)? {
        Response::Reading(r) => Ok(r),
        _ => Err("Unexpected response".into()),
    }
}
pub fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn probe(count: usize) -> Result<Vec<Sample>, String> {
    if !(1..=100).contains(&count) {
        return Err("Probe count must be between 1 and 100".into());
    }
    let (device, _) = open_meter(None, None)?;
    let start = Instant::now();
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        if index > 0 {
            thread::sleep(Duration::from_millis(500));
        }
        samples.push(Sample {
            reading: read_meter(&device)?,
            elapsed_s: start.elapsed().as_secs_f64(),
            unix_ms: timestamp(),
            connection: 1,
            sequence: index as u64 + 1,
        });
    }
    Ok(samples)
}

pub fn verify_hold() -> Result<(), String> {
    let (device, _) = open_meter(None, None)?;
    let original = read_meter(&device)?.flags.hold;
    let toggle = transact(&device, 0x4a, Expected::Ack);
    thread::sleep(Duration::from_millis(250));
    let changed = read_meter(&device);
    let restore = match &changed {
        Ok(reading) if reading.flags.hold == original => Ok(()),
        _ => transact(&device, 0x4a, Expected::Ack).map(|_| ()),
    };
    thread::sleep(Duration::from_millis(250));
    let restored = read_meter(&device)?;
    restore?;
    toggle?;
    if changed?.flags.hold == original || restored.flags.hold != original {
        return Err("HOLD readback did not match the requested state; check the meter".into());
    }
    Ok(())
}

struct Events<F> {
    sender: SyncSender<Event>,
    pending: VecDeque<Event>,
    wake: F,
    alive: bool,
}
impl<F: Fn()> Events<F> {
    fn flush(&mut self) {
        while let Some(event) = self.pending.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => (self.wake)(),
                Err(TrySendError::Full(e)) => {
                    self.pending.push_front(e);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.alive = false;
                    break;
                }
            }
        }
    }
    fn send(&mut self, event: Event) {
        self.pending
            .retain(|old| discriminant(old) != discriminant(&event));
        self.pending.push_back(event);
        self.flush();
    }
}
struct Worker<F> {
    events: Events<F>,
    device: Option<HidDevice>,
    desired: bool,
    preferred: Option<String>,
    bound: Option<DeviceInfo>,
    connection: u64,
    sequence: u64,
    previous: Option<Sample>,
    stats: Statistics,
    segment_started: f64,
    demo: bool,
    interval: Duration,
    next_poll: Instant,
    next_retry: Instant,
    started: Instant,
    missed: u8,
    recorder: Option<Recorder>,
}
impl<F: Fn()> Worker<F> {
    fn status(&mut self, detail: impl Into<String>) {
        self.events.send(Event::Status {
            connected: self.device.is_some(),
            demo: self.demo,
            model: if self.demo {
                "Demo signal".into()
            } else if self.device.is_some() {
                "UT61B+".into()
            } else {
                String::new()
            },
            detail: detail.into(),
        });
    }
    fn stop_recording(&mut self) {
        if let Some(r) = self.recorder.take() {
            if let Err(e) = r.finish() {
                eprintln!("{e}");
                self.events.send(Event::Error(e));
            }
            self.events.send(Event::RecordingStopped);
        }
    }
    fn reset_source(&mut self) {
        self.stop_recording();
        self.device = None;
        self.bound = None;
        self.demo = false;
        self.desired = false;
        self.started = Instant::now();
        self.missed = 0;
        self.next_poll = Instant::now();
    }
    fn scan(&mut self) -> usize {
        match enumerate() {
            Ok(d) => {
                let n = d.len();
                self.events.send(Event::Devices(d));
                n
            }
            Err(e) => {
                self.events.send(Event::Error(e));
                0
            }
        }
    }
    fn command(&mut self, command: Command) -> bool {
        match command {
            Command::Shutdown => return false,
            Command::Scan => {
                self.scan();
            }
            Command::Connect(path) => {
                self.reset_source();
                self.preferred = path;
                self.desired = true;
                self.next_retry = Instant::now();
                self.status("Connecting…");
            }
            Command::Disconnect => {
                self.reset_source();
                self.status("Disconnected");
            }
            Command::Demo => {
                self.reset_source();
                self.connection += 1;
                self.demo = true;
                self.status("Simulated measurements");
            }
            Command::SetInterval(ms) => {
                self.interval = Duration::from_millis(ms.clamp(250, 60_000));
                self.next_poll = Instant::now();
            }
            Command::StartRecording(path) => {
                if self.recorder.is_some() {
                    self.events
                        .send(Event::Error("A recording is already running".into()));
                } else if self.device.is_none() && !self.demo {
                    self.events
                        .send(Event::Error("Connect a meter before recording".into()));
                } else {
                    match Recorder::create(&path) {
                        Ok(r) => {
                            self.events.send(Event::Recording {
                                path: r.path.clone(),
                                count: 0,
                            });
                            self.recorder = Some(r);
                        }
                        Err(e) => self.events.send(Event::Error(e)),
                    }
                }
            }
            Command::StopRecording => self.stop_recording(),
            Command::MeterCommand(c) => {
                if !matches!(c, 0x4a | 0x47 | 0x48 | 0x4b) {
                    self.events
                        .send(Event::Error("Unsupported meter command".into()));
                } else if let Some(d) = &self.device {
                    if let Err(e) = transact(d, c, Expected::Ack) {
                        self.events.send(Event::Error(e));
                    }
                    self.next_poll = Instant::now();
                } else {
                    self.events.send(Event::Error(
                        "Meter controls require a live connection".into(),
                    ));
                }
            }
        }
        true
    }
    fn sample(&mut self, reading: Reading) {
        self.sequence += 1;
        let acquired = Instant::now();
        let sample = Sample {
            elapsed_s: self.started.elapsed().as_secs_f64(),
            unix_ms: timestamp(),
            connection: self.connection,
            sequence: self.sequence,
            reading,
        };
        if self
            .previous
            .as_ref()
            .is_none_or(|last| !sample.same_segment(last))
        {
            self.stats = Statistics::default();
            self.segment_started = sample.elapsed_s;
        }
        if let Some(value) = sample.reading.value {
            self.stats.push(value);
        }
        self.previous = Some(sample.clone());
        let mut error = None;
        if let Some(r) = &mut self.recorder {
            match r.push(&sample) {
                Ok(()) => self.events.send(Event::Recording {
                    path: r.path.clone(),
                    count: r.count,
                }),
                Err(e) => error = Some(e),
            }
        }
        if let Some(e) = error {
            self.events.send(Event::Error(e));
            self.stop_recording();
        }
        self.events.send(Event::Sample {
            sample,
            stats: self.stats,
            acquired,
            segment_started: self.segment_started,
        });
    }
    fn tick(&mut self) {
        if self.desired && self.device.is_none() && Instant::now() >= self.next_retry {
            match open_meter(self.preferred.as_deref(), self.bound.as_ref()) {
                Ok((d, info)) => {
                    self.device = Some(d);
                    self.bound = Some(info);
                    self.connection += 1;
                    self.missed = 0;
                    self.next_poll = Instant::now();
                    self.status("Connected");
                }
                Err(e) => {
                    self.status(e);
                    self.next_retry = Instant::now() + RETRY;
                }
            }
        }
        if Instant::now() < self.next_poll {
            return;
        }
        self.next_poll = Instant::now() + self.interval;
        if self.demo {
            let t = self.started.elapsed().as_secs_f64();
            self.sample(demo_reading(t));
        } else if let Some(d) = &self.device {
            match read_meter(d) {
                Ok(r) => {
                    self.missed = 0;
                    self.sample(r);
                }
                Err(e) => {
                    self.missed += 1;
                    if self.missed >= 3 {
                        self.device = None;
                        self.next_retry = Instant::now() + RETRY;
                        self.status(format!("Connection lost. Retrying… {e}"));
                    }
                }
            }
        }
    }
    fn run(&mut self, commands: Receiver<Command>) {
        let n = self.scan();
        self.status("Waiting for meter");
        self.desired = n <= 1;
        'worker: loop {
            self.events.flush();
            if !self.events.alive {
                break;
            }
            loop {
                match commands.try_recv() {
                    Ok(c) => {
                        if !self.command(c) {
                            break 'worker;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => break 'worker,
                }
            }
            self.tick();
            let now = Instant::now();
            let deadline = if self.demo || self.device.is_some() {
                self.next_poll
            } else if self.desired {
                self.next_retry
            } else {
                now + Duration::from_millis(100)
            };
            match commands.recv_timeout(
                deadline
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(100)),
            ) {
                Ok(c) => {
                    if !self.command(c) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        self.stop_recording();
        self.events.flush();
    }
}

pub fn demo_reading(t: f64) -> Reading {
    let value = 3.3 + 0.025 * (t * 0.75).sin() + 0.004 * (t * 3.7).sin();
    Reading {
        mode: 2,
        mode_name: "DC voltage".into(),
        range: 0,
        display: format!("{value:.3}"),
        value: Some(value),
        unit: "V".into(),
        flags: StatusFlags {
            hold: false,
            relative: false,
            auto_range: true,
            low_battery: false,
            high_voltage: false,
            max: false,
            min: false,
        },
    }
}

pub fn spawn(
    wake: impl Fn() + Send + 'static,
) -> (Sender<Command>, Receiver<Event>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let (etx, erx) = mpsc::sync_channel(256);
    let handle = thread::Builder::new()
        .name("meter-io".into())
        .spawn(move || {
            let now = Instant::now();
            Worker {
                events: Events {
                    sender: etx,
                    pending: VecDeque::new(),
                    wake,
                    alive: true,
                },
                device: None,
                desired: false,
                preferred: None,
                bound: None,
                connection: 0,
                sequence: 0,
                previous: None,
                stats: Statistics::default(),
                segment_started: 0.0,
                demo: false,
                interval: Duration::from_millis(500),
                next_poll: now,
                next_retry: now,
                started: now,
                missed: 0,
                recorder: None,
            }
            .run(rx);
        })
        .expect("Could not start meter worker");
    (tx, erx, handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cable(path: &str, serial: &str) -> DeviceInfo {
        DeviceInfo {
            path: path.into(),
            serial: serial.into(),
            label: "Cable".into(),
        }
    }

    #[test]
    fn reconnect_follows_serial_and_never_substitutes_another_cable() {
        let original = cable("/dev/hidraw9", "one");
        let devices = [cable("/dev/hidraw9", "two"), cable("/dev/hidraw12", "one")];
        assert_eq!(
            select_device(&devices, Some(&original.path), Some(&original))
                .unwrap()
                .path,
            "/dev/hidraw12"
        );
        assert!(select_device(&devices[..1], None, Some(&original)).is_err());
        assert!(select_device(&devices, None, None).is_err());
        assert!(select_device(&devices, Some("missing"), None).is_err());
        let anonymous = cable("/dev/hidraw8", "");
        assert!(select_device(&devices, None, Some(&anonymous)).is_err());
    }

    #[test]
    fn full_event_queue_keeps_latest_sample_and_ordered_status() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut events = Events {
            sender: tx,
            pending: VecDeque::new(),
            wake: || {},
            alive: true,
        };
        events.send(Event::Devices(vec![]));
        let status = |detail: &str| Event::Status {
            connected: false,
            demo: true,
            model: String::new(),
            detail: detail.into(),
        };
        events.send(status("old"));
        for sequence in 1..=3 {
            events.send(Event::Sample {
                sample: Sample {
                    elapsed_s: sequence as f64,
                    unix_ms: 0,
                    connection: 1,
                    sequence,
                    reading: demo_reading(0.0),
                },
                stats: Statistics {
                    count: sequence,
                    min: 3.3,
                    max: 3.3,
                    mean: 3.3,
                },
                acquired: Instant::now(),
                segment_started: 0.0,
            });
        }
        rx.recv().unwrap();
        events.send(status("new"));
        match rx.recv().unwrap() {
            Event::Sample { sample, stats, .. } => {
                assert_eq!(sample.sequence, 3);
                assert_eq!(stats.count, 3);
            }
            _ => panic!("Pending sample was overtaken"),
        }
        events.flush();
        assert!(matches!(rx.recv().unwrap(), Event::Status {detail, ..} if detail == "new"));
        assert!(events.pending.is_empty());
    }
}
