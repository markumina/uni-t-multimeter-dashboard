# UNI-T Multimeter Dashboard

A native desktop dashboard for the **UNI-T UT61B+**: live measurements, interactive trends, and CSV recording over USB. Built with Rust and egui for Linux, with a Windows HID backend.

![Live dashboard with a simulated DC voltage signal](docs/dashboard.png)

*Live measurement view. This screenshot uses the clearly labeled demo signal.*

## Features

- Large measurement display with mode, range, units, and instrument status.
- Trend graph with time windows, pan, zoom, and plot pause.
- Minimum, maximum, average, and span for the current measurement segment.
- Continuous CSV recording, history export, and recorded-session review.
- Automatic reconnect to the original cable and visible stale-reading indicators.
- Meter HOLD, automatic range, relative measurement, and backlight controls.
- Ubuntu `.deb` packaging with an application-menu entry and USB permission rule.

## Compatibility

| Component | Support |
| --- | --- |
| Multimeter | UNI-T UT61B+ |
| USB cable | CH9329 HID adapter, USB ID `1a86:e429` |
| Ubuntu package | Ubuntu 22.04 and newer, Intel/AMD 64-bit (`amd64`) |
| Linux desktop | X11 or Wayland with OpenGL |
| Windows | x64 MSVC compilation checked; runtime and hardware validation pending |

The application checks the meter identity before acquisition. Other UNI-T models, cable chipsets, and ARM64 packages are not currently supported. Linux uses its native `hidraw` interface; a vendor driver is not required.

## Install on Ubuntu

The package can be built locally now. Published packages will appear on the [Releases page](https://github.com/markumina/uni-t-multimeter-dashboard/releases) when a release is available.

Download the `.deb` and `SHA256SUMS` for the same release. From that directory:

```sh
sha256sum --check SHA256SUMS
sudo apt install ./uni-t-multimeter-dashboard_0.1.0-1_amd64.deb
```

Reconnect the USB cable after installation. Open **UNI-T Multimeter Dashboard** from the application menu, or run:

```sh
uni-t-multimeter-dashboard
```

The package includes a udev rule granting the active local desktop user access to the supported cable. Run the application as your normal user.

To upgrade, install the newer `.deb` with the same `sudo apt install ./…deb` command. To remove the application:

```sh
sudo apt remove uni-t-multimeter-dashboard
```

Upgrades and removal preserve your settings and recordings. The `.deb` is managed by APT/dpkg; automatic updates would require an APT repository, which is not currently provided.

## First connection

1. Connect the USB cable and seat the optical connector against the meter's port.
2. Turn on the UT61B+ and enable USB transmission as described in its manual.
3. Launch the dashboard. A single supported cable is selected automatically.
4. With multiple cables, choose the intended device under **Connection**, then select **Connect**.

The status changes to **LIVE** when readings arrive. **Connection → Start demo** provides a simulated signal for exploring the interface without a meter.

## Using the dashboard

### Live measurements and the graph

The main display shows the latest instrument reading. Status badges identify meter HOLD, relative mode, low battery, overload, and other reported states. An overload has no numeric value; it is never recorded as zero.

Use **30s**, **2m**, **10m**, or **All** to select the graph's time window. **Pause plot** freezes the graph while acquisition and recording continue. **Meter controls** sends commands to the physical instrument.

| Action | Interaction |
| --- | --- |
| Inspect a plot point | Hover over the graph |
| Pan | Drag the graph |
| Zoom | Scroll over the graph |
| Return to the rolling view | **Fit view** |
| Export retained history | **Export CSV** or **Ctrl+S** |

Statistics restart when the connection, measurement mode, unit, or relative setting changes. This keeps unrelated measurements separate. The request interval can be set from 250 ms to 5 seconds under **Connection**; faster requests may repeat the meter's current value and do not increase its measurement bandwidth.

### Record and export

Select **Record** to write each acquired measurement to a new CSV file. **Stop recording** finishes the file. Closing the application also finishes an active recording.

Recording continues across a temporary disconnect, with gaps preserved. Reconnection follows the original cable's serial number; a cable without a serial number must return on its original device path. Stop recording before switching sources.

**Export CSV** saves the retained display history, up to 50,000 readings. Continuous recording writes all acquired readings to disk, including readings omitted from the display if the UI falls behind. Existing files are never overwritten.

### Review a session

Open **Sessions** and select **Review**, or use **Open CSV** to enter the path to a dashboard recording. Reviewing a file disconnects live acquisition. A recording with multiple measurement segments provides a segment selector.

![Recorded-session review with a two-minute example signal](docs/session.png)

*Session review using generated demonstration data.*

CSV files include Unix timestamps, monotonic elapsed time, connection and sequence numbers, displayed and numeric values, units, mode, range, and status flags. Values remain in the meter's displayed units. Imports require the dashboard's CSV schema and are limited to 128 MiB and one million readings.

## Settings and recordings

| Launch method | Settings | Recordings |
| --- | --- | --- |
| Installed Linux app | `~/.config/uni-t-multimeter-dashboard/settings.json` | `~/.local/share/uni-t-multimeter-dashboard/recordings/` |
| Project launcher `./run.sh` | `settings.json` in the project | `recordings/` in the project |
| `--data-dir DIR` | `DIR/settings.json` | `DIR/recordings/` |

Linux respects absolute `XDG_CONFIG_HOME` and `XDG_DATA_HOME` overrides. Windows uses `%LOCALAPPDATA%\uni-t-multimeter-dashboard\`. Existing project recordings stay in place; use **Open CSV** to review them from an installed copy, or launch with `--data-dir` pointing to the project.

Filename timestamps are UTC. CSV timestamps are Unix milliseconds; elapsed time remains monotonic even if the system clock is corrected.

## Build from source

Requires Rust 1.92 or newer and a C compiler. On Ubuntu:

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev \
  libx11-dev libxrandr-dev libxi-dev libgl1-mesa-dev
git clone https://github.com/markumina/uni-t-multimeter-dashboard.git
cd uni-t-multimeter-dashboard
./run.sh
```

`run.sh` builds the optimized executable and keeps settings, recordings, Cargo downloads, and build artifacts in the project. It uses a project-local Rust toolchain when present, otherwise the installed toolchain.

For a standard Cargo build:

```sh
cargo build --release --locked
./target/release/uni-t-multimeter-dashboard
```

Source builds need the USB permission rule installed once:

```sh
sudo install -m 644 packaging/70-uni-t-multimeter.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
```

Reconnect the cable afterward. Headless or remote sessions may need an administrator-managed device group because `uaccess` applies to the active local desktop session.

### Build the Ubuntu package

Build on Ubuntu 22.04 to retain that runtime baseline:

```sh
sudo apt install dpkg-dev binutils jq desktop-file-utils
./scripts/package-deb
```

The `.deb` and `SHA256SUMS` are written to `target/dist/`. The script builds, stages, and inspects the package without installing it or requiring root. See [packaging and releases](docs/releasing.md) for validation and the release process.

## Command line

```sh
uni-t-multimeter-dashboard --demo
uni-t-multimeter-dashboard --replay /path/to/recording.csv
uni-t-multimeter-dashboard --data-dir /path/to/workspace
uni-t-multimeter-dashboard --probe 3
```

`--probe` reads the physical meter without opening a window and prints one JSON object per reading. It accepts 1–100 readings. `--help` lists all options.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No cable found | Confirm USB ID `1a86:e429` with `lsusb`; check the cable connection. |
| Permission denied | Install the supplied rule, then reconnect the cable. A temporary `setfacl` grant is lost when the device is recreated. |
| Cable found, meter does not respond | Check meter power, USB transmission mode, and optical connector placement. |
| Unsupported meter | This release accepts the UT61B+ identity only. |
| Reading appears frozen | Check the meter's HOLD state. Plot pause affects only the graph. |
| Recordings are missing after installing | Source and installed copies use different folders; see **Settings and recordings** above. |

## Development

```sh
./scripts/cargo fmt --check
./scripts/cargo clippy --locked --all-targets -- -D warnings
./scripts/cargo test --locked
```

Tests cover captured protocol frames, checksums, range decoding, overloads, CSV validation, reconnect selection, background recording, shutdown, storage paths, and the UI record/replay workflow. GitHub Actions checks Linux and Windows compilation and prepares an Ubuntu package for inspection.

Physical checks have covered UT61B+ identity, AC-voltage acquisition, and HOLD readback. Other measurement functions and Windows runtime behavior require hardware validation.

See [architecture](docs/architecture.md), [protocol notes](docs/protocol.md), and [release preparation](docs/releasing.md). Report reproducible problems through [GitHub Issues](https://github.com/markumina/uni-t-multimeter-dashboard/issues), including the meter model, USB ID, operating system, and error text.

## License

MIT. UNI-T is a trademark of its owner. This is an independent project.
