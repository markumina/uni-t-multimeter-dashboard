# Architecture

The application separates acquisition, storage, and presentation:

| Module | Responsibility |
| --- | --- |
| `protocol` | HID report framing, checksums, model-specific decoding |
| `device` | Device discovery, acquisition worker, reconnects, meter commands |
| `session` | Timestamped samples, statistics, CSV recording and replay |
| `storage` | Platform data directories and portable workspaces |
| `app` / `theme` | Desktop workspace, chart navigation, presentation |

The acquisition worker owns the HID handle, statistics, and active recorder. USB reads have a bounded timeout. Recording writes happen on that worker; the UI receives samples and connection events through a bounded channel. If the UI cannot keep up, pending events coalesce to their latest state. Recording and statistics still receive every acquired measurement. Acquisition timestamps keep delayed readings visibly stale.

The UI retains at most 50,000 live samples. A recording is streamed to disk and flushed after each row; shutdown flushes and synchronizes the file. CSV files use exclusive creation to protect existing recordings. Wall-clock timestamps may move backward when the system clock is corrected; monotonic elapsed time defines sample ordering. Connection generations mark reconnects, and sequence numbers reveal omitted display samples. The chart breaks lines at gaps and separates unrelated measurement segments.

Session loading and snapshot export run on separate workers. Loading validates the schema, finite numeric values, mode and unit consistency, sample ordering, and size limits (128 MiB and one million samples).

Graphics use egui/eframe with the OpenGL renderer. The same application code targets Linux and Windows, with platform-specific HID backends selected in Cargo. Device compatibility is checked independently of the operating system.

Installed Linux copies store settings and recordings in XDG configuration and data directories. Windows uses local application data. An explicit `--data-dir` keeps both in one workspace; the project launcher uses this to retain the existing checkout layout. Package removal never deletes user files.
