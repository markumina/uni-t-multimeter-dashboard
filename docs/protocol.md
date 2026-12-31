# UT61B+ communication

The supported cable enumerates as vendor `1a86`, product `e429`, using a vendor-defined HID interface. Linux exposes it through `hidraw`; Windows uses its native HID API. Device paths are discovered at runtime.

An output report contains a zero report ID, a one-byte transport length, and a UNI-T frame. The report is zero-padded to 65 bytes including the report ID. Input reports begin with the transport length, without the report ID.

The UNI-T frame begins with `AB CD`, followed by the remaining length, payload, and a big-endian additive checksum. The checksum covers the UNI-T header, length, and payload. Transport padding is excluded.

| Command | Purpose |
| --- | --- |
| `5F`, then `30` | Request and retrieve the model name |
| `5E` | Request a measurement |
| `4A` | Toggle HOLD |
| `47` | Enable automatic range |
| `48` | Toggle relative measurement |
| `4B` | Toggle backlight |

The parser verifies the outer length, inner length, header, checksum, supported mode, and range before accepting a measurement. Overload is represented by a missing numeric value, not zero. Numeric readings remain in their displayed units; a range change that changes units starts a new graph/statistics segment.

The application recognizes the UT61B+ voltage, current, resistance, continuity, diode, capacitance, frequency, duty-cycle, and temperature mode encodings. Availability depends on the instrument's selected function. Only the UT61B+ identity is accepted.

Protocol behavior and unit tables were checked against these public references:

- [UT61+ protocol implementation](https://github.com/ljakob/unit_ut61eplus)
- [UT161B / CH9329 transport observations](https://github.com/mbraune/ut161b)
- [Linux hidraw interface](https://www.kernel.org/doc/html/latest/hid/hidraw.html)
- [HIDAPI](https://github.com/libusb/hidapi)

The parser is independently implemented. Captured UT61B+ identity and AC-voltage packets are included as regression fixtures. Physical validation of additional measurement functions is useful before relying on a new mode for long unattended recordings.
