use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use uni_t_multimeter_dashboard::{
    device::{self, Command, Event},
    session,
};

#[test]
fn worker_records_demo_and_flushes_on_stop() {
    record_demo(false);
}

#[test]
fn worker_flushes_active_recording_on_shutdown() {
    record_demo(true);
}

fn record_demo(shutdown_while_recording: bool) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-data");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "worker-{}-{}-{shutdown_while_recording}.csv",
        std::process::id(),
        device::timestamp()
    ));
    let (tx, rx, handle) = device::spawn(|| {});
    tx.send(Command::Demo).unwrap();
    tx.send(Command::SetInterval(250)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < deadline, "Demo did not start");
        if matches!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            Event::Status { demo: true, .. }
        ) {
            break;
        }
    }
    tx.send(Command::StartRecording(path.clone())).unwrap();
    let mut count = 0;
    while count < 3 {
        assert!(Instant::now() < deadline, "Recording timed out");
        match rx.recv_timeout(Duration::from_secs(1)).unwrap() {
            Event::Recording { count: n, .. } => count = n,
            Event::Error(e) => panic!("Recording failed: {e}"),
            _ => {}
        }
    }
    if !shutdown_while_recording {
        tx.send(Command::StopRecording).unwrap();
        while !matches!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            Event::RecordingStopped
        ) {}
    }
    tx.send(Command::Shutdown).unwrap();
    drop(rx);
    handle.join().unwrap();
    let samples = session::load_csv(&path).unwrap();
    assert!(samples.len() >= 3);
    assert!(
        samples
            .iter()
            .all(|s| s.reading.mode == 2 && s.reading.value.is_some())
    );
    assert!(samples.windows(2).all(|s| s[1].elapsed_s > s[0].elapsed_s));
    assert!(
        samples
            .windows(2)
            .all(|s| s[1].sequence == s[0].sequence + 1 && s[1].connection == s[0].connection)
    );
    fs::remove_file(path).unwrap();
}
