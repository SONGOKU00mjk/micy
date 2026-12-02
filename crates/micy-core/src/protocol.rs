//! Codec for the ATK "BITMOUSE" configuration protocol.
//!
//! This is the protocol spoken by newer ATK/VXE hardware, including the
//! `373b:1216` "NK mouse NANO dongle" used by the ATK A9 Plus NK. It is *not*
//! the older 16-byte EEPROM protocol on usage page `0xff02`.
//!
//! Precedents used instead of guessing (see `docs/PROTOCOL.md`):
//!
//! * OpenMouse `src/bitmouse/index.ts` and `src/drivers/atk/bitmouse-hid.ts`
//!   (framing, command ids, request lengths, DPI/button records).
//! * HaloBattery `providers/atk_bitmouse.py` (independent battery capture for
//!   this exact `373b:1216` receiver).
//! * ATK HUB 3.2.27 vendor bundle (button-remap command `5`, profile command
//!   `10`, sensor-mode command `31`, key classification enum, HID keycodes).
//!
//! Wire format
//! -----------
//! Requests are 64-byte HID output reports on report id `0x08`:
//!
//! ```text
//! [0] report id    0x08
//! [1] checksum     low byte of the sum of bytes 2..=63
//! [2] marker       0x72
//! [3] param_len    vendor request-length field
//! [4] sequence     0
//! [5] target       0 = device/dongle, 1 = mouse behind a receiver
//! [6] command      command id
//! [7] reply_len    expected reply payload length
//! [8..]            payload, zero padded
//! ```
//!
//! Replies keep the report id but drop the checksum byte, so the payload
//! starts at byte 7 and the tail past the reported length is stale padding.

use std::fmt;

pub const REPORT_ID: u8 = 0x08;
/// Full HID report, including the report id byte.
pub const REPORT_LEN: usize = 64;
/// Vendor frame, excluding the report id byte.
pub const FRAME_LEN: usize = REPORT_LEN - 1;
pub const MARKER: u8 = 0x72;
pub const ERROR_STATUS: u8 = 0xff;
/// Payload starts here in a request (checksum included).
pub const REQUEST_PAYLOAD_OFFSET: usize = 7;
/// Payload starts here in a reply (no checksum byte).
pub const REPLY_PAYLOAD_OFFSET: usize = 7;
pub const MAX_PAYLOAD: usize = FRAME_LEN - REQUEST_PAYLOAD_OFFSET;

/// `target` byte values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The addressed device: a wired mouse, or the dongle itself.
    Device = 0x00,
    /// The mouse relayed by a 2.4 GHz receiver.
    Mouse = 0x01,
}

/// Command ids, transcribed from the vendor bundle and OpenMouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CommandId {
    SetReportRate = 1,
    SetDpi = 2,
    SetSilentHeight = 3,
    SetButtonKey = 5,
    SetMacroKey = 6,
    GetBatteryLevel = 7,
    GetCurrentWorkerMode = 8,
    GetCurrentMouseConfig = 9,
    SetCurrentMouseConfig = 10,
    SetLinearCorrection = 11,
    SetRippleControl = 12,
    SetMotionSync = 13,
    SetBatteryChargingStatus = 15,
    SetLedLightEffect = 20,
    SetSensorSleepTime = 21,
    SetStabilizationTime = 22,
    GetAddressData = 23,
    GetDeviceType = 26,
    SetFarDistance = 27,
    GetDeviceVersion = 28,
    SetSensorModel = 31,
    MouseCidMid = 74,
    GetDongleConnectStatus = 129,
    SetDonglePairMode = 130,
    ClearDonglePairInfo = 131,
    GetDonglePairStatus = 132,
    GetDongleVersion = 136,
    GetMouseCidMidDongle = 137,
}

impl CommandId {
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// `(param_len, reply_len)` as sent by the vendor software.
    ///
    /// The firmware rejects a mismatched pair, so these are copied rather than
    /// derived. Commands absent from this table are the ones the app never
    /// writes (macros, LED effects, pairing).
    pub const fn lengths(self) -> (u8, u8) {
        use CommandId::*;
        match self {
            SetReportRate => (3, 1),
            SetDpi => (12, 10),
            SetSilentHeight => (4, 2),
            SetButtonKey => (8, 5),
            SetMacroKey => (14, 11),
            GetBatteryLevel => (2, 1),
            GetCurrentWorkerMode => (2, 1),
            GetCurrentMouseConfig => (19, 17),
            SetCurrentMouseConfig => (3, 1),
            SetLinearCorrection => (3, 1),
            SetRippleControl => (3, 1),
            SetMotionSync => (3, 1),
            SetBatteryChargingStatus => (2, 1),
            SetLedLightEffect => (6, 3),
            SetSensorSleepTime => (5, 2),
            SetStabilizationTime => (3, 1),
            GetAddressData => (10, 13),
            GetDeviceType => (2, 1),
            SetFarDistance => (3, 1),
            GetDeviceVersion => (5, 3),
            SetSensorModel => (3, 1),
            MouseCidMid => (8, 6),
            GetDongleConnectStatus => (3, 1),
            SetDonglePairMode => (3, 0),
            ClearDonglePairInfo => (3, 0),
            GetDonglePairStatus => (3, 1),
            GetDongleVersion => (5, 3),
            GetMouseCidMidDongle => (8, 6),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub command: u8,
    pub target: u8,
    pub payload: Vec<u8>,
    pub param_len: u8,
    pub reply_len: u8,
}

impl Request {
    pub fn new(id: CommandId, target: Target) -> Self {
        let (param_len, reply_len) = id.lengths();
        Self {
            command: id.id(),
            target: target as u8,
            payload: Vec::new(),
            param_len,
            reply_len,
        }
    }

    pub fn id(id: CommandId) -> Self {
        Self::new(id, Target::Mouse)
    }

    pub fn with_payload(mut self, payload: impl Into<Vec<u8>>) -> Self {
        self.payload = payload.into();
        self
    }

    pub fn target(mut self, target: Target) -> Self {
        self.target = target as u8;
        self
    }

    /// Serialize into the 64-byte HID report.
    pub fn encode(&self) -> Result<[u8; REPORT_LEN], ProtocolError> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(ProtocolError::PayloadTooLong(self.payload.len()));
        }
        let mut frame = [0u8; REPORT_LEN];
        frame[0] = REPORT_ID;
        frame[2] = MARKER;
        frame[3] = self.param_len;
        frame[4] = 0; // sequence
        frame[5] = self.target;
        frame[6] = self.command;
        frame[7] = self.reply_len;
        frame[8..8 + self.payload.len()].copy_from_slice(&self.payload);
        frame[1] = checksum(&frame);
        Ok(frame)
    }
}

/// Checksum over the vendor frame, i.e. bytes 2..=63 of the report.
pub fn checksum(report: &[u8; REPORT_LEN]) -> u8 {
    report[2..].iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub command: u8,
    pub target: u8,
    pub status: u8,
    pub sequence: u8,
    pub payload: Vec<u8>,
}

impl Reply {
    pub fn is_error(&self) -> bool {
        self.status == ERROR_STATUS
    }

    pub fn decode(report: &[u8]) -> Result<Self, ProtocolError> {
        if report.len() < REPLY_PAYLOAD_OFFSET {
            return Err(ProtocolError::ShortReply(report.len()));
        }
        if report[0] != REPORT_ID {
            return Err(ProtocolError::BadReportId(report[0]));
        }
        if report[1] != MARKER {
            return Err(ProtocolError::BadMarker(report[1]));
        }
        let reported = report[6] as usize;
        let available = report.len().saturating_sub(REPLY_PAYLOAD_OFFSET);
        let len = reported.min(available);
        Ok(Self {
            status: report[2],
            sequence: report[3],
            target: report[4],
            command: report[5],
            payload: report[REPLY_PAYLOAD_OFFSET..REPLY_PAYLOAD_OFFSET + len].to_vec(),
        })
    }

    pub fn byte(&self) -> Option<u8> {
        self.payload.first().copied()
    }

    pub fn u16_le(&self, offset: usize) -> Option<u16> {
        let lo = *self.payload.get(offset)? as u16;
        let hi = *self.payload.get(offset + 1)? as u16;
        Some(lo | (hi << 8))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("payload is {0} bytes, at most {MAX_PAYLOAD} fit in a frame")]
    PayloadTooLong(usize),
    #[error("reply is only {0} bytes")]
    ShortReply(usize),
    #[error("unexpected report id {0:#04x}")]
    BadReportId(u8),
    #[error("unexpected frame marker {0:#04x}")]
    BadMarker(u8),
    #[error("reply payload is too short")]
    ShortPayload,
}

// ---------------------------------------------------------------------------
// Settings records
// ---------------------------------------------------------------------------

/// Decoded `GetCurrentMouseConfig` payload (17 bytes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceConfig {
    pub profile: u8,
    pub config_version: u8,
    pub polling_code: u8,
    pub silent_height: u8,
    pub offset_calibration: u8,
    pub motion_sync: bool,
    pub linear_correction: bool,
    pub ripple_control: bool,
    pub sleep_seconds: u16,
    pub debounce_ms: u8,
}

impl DeviceConfig {
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        if payload.len() < 12 {
            return Err(ProtocolError::ShortPayload);
        }
        Ok(Self {
            profile: payload[0],
            config_version: payload[1],
            polling_code: payload[2],
            silent_height: payload[4],
            offset_calibration: payload[5],
            motion_sync: payload[6] == 1,
            linear_correction: payload[7] == 1,
            ripple_control: payload[8] == 1,
            sleep_seconds: payload[9] as u16 | ((payload[10] as u16) << 8),
            debounce_ms: payload[11],
        })
    }

    /// Vendor lift-off level (1..=11). The vendor UI shows
    /// `offsetCalibration + 1`; the store writes `level - 1`.
    pub fn lift_off_level(&self) -> u8 {
        self.offset_calibration.saturating_add(1)
    }

    pub fn lift_off_mm(&self) -> f32 {
        lift_off_millimetres(self.lift_off_level())
    }
}

pub fn lift_off_millimetres(level: u8) -> f32 {
    (level as f32 + 6.0) / 10.0
}

/// Inverse of [`lift_off_millimetres`]: level 1 = 0.7 mm, level 11 = 1.7 mm.
pub fn lift_off_level(millimetres: f32) -> u8 {
    (millimetres * 10.0 - 6.0).round().clamp(1.0, 11.0) as u8
}

/// Polling-rate code ↔ hertz.
pub const POLLING_RATES: &[(u8, u16)] = &[
    (0, 1000),
    (1, 500),
    (2, 250),
    (3, 125),
    (4, 8000),
    (5, 4000),
    (6, 2000),
];

pub fn polling_code_from_hz(hz: u16) -> Option<u8> {
    POLLING_RATES
        .iter()
        .find(|(_, r)| *r == hz)
        .map(|(c, _)| *c)
}

pub fn polling_hz_from_code(code: u8) -> Option<u16> {
    POLLING_RATES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, r)| *r)
}

/// `GetDeviceType` values.
pub fn device_type_max_polling(code: u8) -> Option<u16> {
    Some(match code {
        0 | 2 => 1000, // dongle1K / wired1K
        4 | 6 => 2000, // dongle2K / wired2K
        1 | 7 => 4000, // dongle4K / wired4K
        3 | 5 => 8000, // wired8K / dongle8K
        _ => return None,
    })
}

pub fn device_type_name(code: u8) -> &'static str {
    match code {
        0 => "1K receiver",
        1 => "4K receiver",
        2 => "Wired 1K",
        3 => "Wired 8K",
        4 => "2K receiver",
        5 => "8K receiver",
        6 => "Wired 2K",
        7 => "Wired 4K",
        _ => "Unknown link",
    }
}

/// Sensor sampling modes (`SetSensorModel`).
pub const SENSOR_MODES: &[(u8, &str)] =
    &[(0, "Authentic"), (4, "Competitive"), (5, "Competitive Max")];

pub fn sensor_mode_name(code: u8) -> Option<&'static str> {
    SENSOR_MODES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, n)| *n)
}

// ---------------------------------------------------------------------------
// DPI
// ---------------------------------------------------------------------------

pub const DPI_STAGES: usize = 8;
pub const DPI_STAGE_BYTES: usize = 8;
/// The DPI table is read in ten-byte chunks starting at address 1.
pub const DPI_BLOCK_START: u16 = 1;
pub const DPI_BLOCK_CHUNK: u16 = 10;
pub const DPI_BLOCK_CHUNKS: usize = 7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DpiStage {
    pub x: u16,
    pub y: u16,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl DpiStage {
    pub fn is_configured(&self) -> bool {
        self.x != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DpiBlock {
    pub current_index: u8,
    pub stage_count: u8,
    pub stages: [DpiStage; DPI_STAGES],
}

impl Default for DpiBlock {
    fn default() -> Self {
        Self {
            current_index: 0,
            stage_count: DPI_STAGES as u8,
            stages: [DpiStage::default(); DPI_STAGES],
        }
    }
}

impl DpiBlock {
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let needed = 2 + DPI_STAGES * DPI_STAGE_BYTES;
        if bytes.len() < needed {
            return Err(ProtocolError::ShortPayload);
        }
        let mut stages = [DpiStage::default(); DPI_STAGES];
        for (index, stage) in stages.iter_mut().enumerate() {
            let at = 2 + index * DPI_STAGE_BYTES;
            *stage = DpiStage {
                x: u16::from_le_bytes([bytes[at], bytes[at + 1]]),
                y: u16::from_le_bytes([bytes[at + 2], bytes[at + 3]]),
                blue: bytes[at + 4],
                green: bytes[at + 5],
                red: bytes[at + 6],
            };
        }
        Ok(Self {
            current_index: bytes[0],
            stage_count: bytes[1],
            stages,
        })
    }

    pub fn addresses() -> impl Iterator<Item = u16> {
        (0..DPI_BLOCK_CHUNKS).map(|i| DPI_BLOCK_START + i as u16 * DPI_BLOCK_CHUNK)
    }

    /// The leading run of stages that hold a DPI value.
    pub fn enabled(&self) -> &[DpiStage] {
        let limit = (self.stage_count as usize).clamp(1, DPI_STAGES);
        let end = self.stages[..limit]
            .iter()
            .position(|s| !s.is_configured())
            .unwrap_or(limit);
        &self.stages[..end.max(1)]
    }

    pub fn active(&self) -> Option<DpiStage> {
        self.stages.get(self.current_index as usize).copied()
    }
}

/// `SetDpi` payload: one stage plus an "apply it now" flag.
pub fn set_dpi_payload(index: u8, stage: &DpiStage, enable: bool) -> Vec<u8> {
    vec![
        index,
        (stage.x & 0xff) as u8,
        (stage.x >> 8) as u8,
        (stage.y & 0xff) as u8,
        (stage.y >> 8) as u8,
        stage.blue,
        stage.green,
        stage.red,
        0,
        u8::from(enable),
    ]
}

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

pub const BUTTON_KEYS: [&str; 6] = ["Left", "Right", "Middle", "Back", "Forward", "Bottom"];
/// Address of each button's five-byte record in the key table.
pub const BUTTON_ADDRESSES: [u16; 3] = [82, 92, 102];
pub const KEY_RECORD_LEN: usize = 5;
pub const KEY_RECORD_COUNT: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    Back = 3,
    Forward = 4,
}

impl MouseButton {
    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "Left click",
            MouseButton::Right => "Right click",
            MouseButton::Middle => "Middle click",
            MouseButton::Back => "Back",
            MouseButton::Forward => "Forward",
        }
    }

    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => MouseButton::Left,
            1 => MouseButton::Right,
            2 => MouseButton::Middle,
            3 => MouseButton::Back,
            4 => MouseButton::Forward,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl ScrollDirection {
    pub fn name(self) -> &'static str {
        match self {
            ScrollDirection::Up => "Scroll up",
            ScrollDirection::Down => "Scroll down",
            ScrollDirection::Left => "Scroll left",
            ScrollDirection::Right => "Scroll right",
        }
    }
}

/// One remappable action, matching the vendor's key classification enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// The firmware default for that physical button.
    Default,
    Disabled,
    Mouse(MouseButton),
    DpiCycle,
    DpiUp,
    DpiDown,
    Scroll(ScrollDirection),
    Profile(u8),
    ProfileLoop,
    Keyboard {
        modifiers: u8,
        usage: u8,
    },
}

impl KeyAction {
    pub const KEY_CLASS_NONE: u8 = 0;
    pub const KEY_CLASS_MOUSE: u8 = 1;
    pub const KEY_CLASS_KEYBOARD: u8 = 3;
    pub const KEY_CLASS_DPI_CYCLE: u8 = 10;
    pub const KEY_CLASS_DPI_UP: u8 = 11;
    pub const KEY_CLASS_DPI_DOWN: u8 = 12;
    pub const KEY_CLASS_SCROLL_UP: u8 = 13;
    pub const KEY_CLASS_SCROLL_DOWN: u8 = 14;
    pub const KEY_CLASS_SCROLL_LEFT: u8 = 15;
    pub const KEY_CLASS_SCROLL_RIGHT: u8 = 16;
    pub const KEY_CLASS_PROFILE_1: u8 = 17;
    pub const KEY_CLASS_PROFILE_LOOP: u8 = 21;
    pub const KEY_CLASS_DISABLED: u8 = 255;

    /// Encodes into the five-byte *stored* record
    /// `[class, modifier, mouse, keycode_lo, keycode_hi]` used by
    /// `GetAddressData`.
    pub fn to_record(self) -> [u8; KEY_RECORD_LEN] {
        match self {
            KeyAction::Default => [Self::KEY_CLASS_NONE, 0, 0, 0, 0],
            KeyAction::Disabled => [Self::KEY_CLASS_DISABLED, 0, 0, 0, 0],
            KeyAction::Mouse(button) => [Self::KEY_CLASS_MOUSE, 0, button as u8, 0, 0],
            KeyAction::DpiCycle => [Self::KEY_CLASS_DPI_CYCLE, 0, 0, 0, 0],
            KeyAction::DpiUp => [Self::KEY_CLASS_DPI_UP, 0, 0, 0, 0],
            KeyAction::DpiDown => [Self::KEY_CLASS_DPI_DOWN, 0, 0, 0, 0],
            KeyAction::Scroll(direction) => {
                let class = match direction {
                    ScrollDirection::Up => Self::KEY_CLASS_SCROLL_UP,
                    ScrollDirection::Down => Self::KEY_CLASS_SCROLL_DOWN,
                    ScrollDirection::Left => Self::KEY_CLASS_SCROLL_LEFT,
                    ScrollDirection::Right => Self::KEY_CLASS_SCROLL_RIGHT,
                };
                [class, 0, 0, 0, 0]
            }
            KeyAction::Profile(index) => [
                Self::KEY_CLASS_PROFILE_1.saturating_add(index.min(3)),
                0,
                0,
                0,
                0,
            ],
            KeyAction::ProfileLoop => [Self::KEY_CLASS_PROFILE_LOOP, 0, 0, 0, 0],
            KeyAction::Keyboard { modifiers, usage } => {
                [Self::KEY_CLASS_KEYBOARD, modifiers, 0, usage, 0]
            }
        }
    }

    /// Encodes into the four bytes that follow `keyIndex` in a `SetButtonKey`
    /// payload. This is *not* the stored record: the firmware swaps the
    /// modifier and mouse slots, and a mouse click uses `[0, value, 0]`
    /// where a key uses `[modifier, code_lo, code_hi]`.
    ///
    /// Transcribed from `sw.setKey` in the vendor bundle.
    pub fn to_wire_bytes(self) -> [u8; 4] {
        match self {
            KeyAction::Mouse(button) => [Self::KEY_CLASS_MOUSE, 0, button as u8, 0],
            KeyAction::Keyboard { modifiers, usage } => {
                [Self::KEY_CLASS_KEYBOARD, modifiers, usage, 0]
            }
            other => {
                let record = other.to_record();
                [record[0], 0, 0, 0]
            }
        }
    }

    pub fn from_record(record: &[u8]) -> Self {
        if record.len() < KEY_RECORD_LEN {
            return KeyAction::Default;
        }
        let class = record[0];
        match class {
            Self::KEY_CLASS_NONE => KeyAction::Default,
            Self::KEY_CLASS_MOUSE => MouseButton::from_value(record[2])
                .map(KeyAction::Mouse)
                .unwrap_or(KeyAction::Default),
            Self::KEY_CLASS_KEYBOARD => KeyAction::Keyboard {
                modifiers: record[1],
                usage: record[3],
            },
            Self::KEY_CLASS_DPI_CYCLE => KeyAction::DpiCycle,
            Self::KEY_CLASS_DPI_UP => KeyAction::DpiUp,
            Self::KEY_CLASS_DPI_DOWN => KeyAction::DpiDown,
            Self::KEY_CLASS_SCROLL_UP => KeyAction::Scroll(ScrollDirection::Up),
            Self::KEY_CLASS_SCROLL_DOWN => KeyAction::Scroll(ScrollDirection::Down),
            Self::KEY_CLASS_SCROLL_LEFT => KeyAction::Scroll(ScrollDirection::Left),
            Self::KEY_CLASS_SCROLL_RIGHT => KeyAction::Scroll(ScrollDirection::Right),
            Self::KEY_CLASS_PROFILE_1..=20 => KeyAction::Profile(class - 17),
            Self::KEY_CLASS_PROFILE_LOOP => KeyAction::ProfileLoop,
            Self::KEY_CLASS_DISABLED => KeyAction::Disabled,
            _ => KeyAction::Default,
        }
    }

    /// The record a button falls back to when the table is blank.
    pub fn firmware_default(button_index: usize) -> Self {
        match button_index {
            0 => KeyAction::Mouse(MouseButton::Left),
            1 => KeyAction::Mouse(MouseButton::Right),
            2 => KeyAction::Mouse(MouseButton::Middle),
            3 => KeyAction::Mouse(MouseButton::Back),
            4 => KeyAction::Mouse(MouseButton::Forward),
            _ => KeyAction::DpiCycle,
        }
    }
}

/// `SetButtonKey` payload: `keyIndex` followed by the four wire bytes.
pub fn set_button_payload(index: u8, action: KeyAction, is_default: bool) -> Vec<u8> {
    let action = if is_default {
        KeyAction::firmware_default(index as usize)
    } else {
        action
    };
    let mut payload = Vec::with_capacity(1 + 4);
    payload.push(index);
    payload.extend_from_slice(&action.to_wire_bytes());
    payload
}

// ---------------------------------------------------------------------------
// Identity helpers
// ---------------------------------------------------------------------------

pub fn decode_version(payload: &[u8]) -> Option<String> {
    if payload.len() < 3 {
        return None;
    }
    Some(format!("{}.{}.{}", payload[0], payload[1], payload[2]))
}

/// `MouseCidMid` reply: byte 0 is the operation, byte 1 the cid, bytes 2..6
/// the mid as a little-endian u32.
pub fn decode_cid_mid(payload: &[u8]) -> Option<(u8, u32)> {
    if payload.len() < 6 {
        return None;
    }
    let cid = payload[1];
    let mid = u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]);
    Some((cid, mid))
}

/// `GetAddressData` reply: address (2 LE), length (1), then the bytes.
pub fn decode_address_data(payload: &[u8]) -> Option<(u16, u8, &[u8])> {
    if payload.len() < 3 {
        return None;
    }
    let address = u16::from_le_bytes([payload[0], payload[1]]);
    let len = payload[2];
    let data = payload.get(3..3 + len as usize)?;
    Some((address, len, data))
}

// ---------------------------------------------------------------------------
// Keyboard table used by the remap dialog
// ---------------------------------------------------------------------------

/// A curated subset of HID keyboard usages, using the vendor's `KC_*` numeric
/// values (which are plain USB HID usage ids).
pub const KEYBOARD_KEYS: &[(u8, &str)] = &[
    (4, "A"),
    (5, "B"),
    (6, "C"),
    (7, "D"),
    (8, "E"),
    (9, "F"),
    (10, "G"),
    (11, "H"),
    (12, "I"),
    (13, "J"),
    (14, "K"),
    (15, "L"),
    (16, "M"),
    (17, "N"),
    (18, "O"),
    (19, "P"),
    (20, "Q"),
    (21, "R"),
    (22, "S"),
    (23, "T"),
    (24, "U"),
    (25, "V"),
    (26, "W"),
    (27, "X"),
    (28, "Y"),
    (29, "Z"),
    (30, "1"),
    (31, "2"),
    (32, "3"),
    (33, "4"),
    (34, "5"),
    (35, "6"),
    (36, "7"),
    (37, "8"),
    (38, "9"),
    (39, "0"),
    (40, "Enter"),
    (41, "Escape"),
    (42, "Backspace"),
    (43, "Tab"),
    (44, "Space"),
    (45, "-"),
    (46, "="),
    (47, "["),
    (48, "]"),
    (49, "\\"),
    (51, ";"),
    (52, "'"),
    (53, "`"),
    (54, ","),
    (55, "."),
    (56, "/"),
    (57, "Caps Lock"),
    (58, "F1"),
    (59, "F2"),
    (60, "F3"),
    (61, "F4"),
    (62, "F5"),
    (63, "F6"),
    (64, "F7"),
    (65, "F8"),
    (66, "F9"),
    (67, "F10"),
    (68, "F11"),
    (69, "F12"),
    (70, "Print Screen"),
    (71, "Scroll Lock"),
    (72, "Pause"),
    (73, "Insert"),
    (74, "Home"),
    (75, "Page Up"),
    (76, "Delete"),
    (77, "End"),
    (78, "Page Down"),
    (79, "Right"),
    (80, "Left"),
    (81, "Down"),
    (82, "Up"),
    (83, "Num Lock"),
    (84, "Keypad /"),
    (85, "Keypad *"),
    (86, "Keypad -"),
    (87, "Keypad +"),
    (88, "Keypad Enter"),
    (89, "Keypad 1"),
    (90, "Keypad 2"),
    (91, "Keypad 3"),
    (92, "Keypad 4"),
    (93, "Keypad 5"),
    (94, "Keypad 6"),
    (95, "Keypad 7"),
    (96, "Keypad 8"),
    (97, "Keypad 9"),
    (98, "Keypad 0"),
    (99, "Keypad ."),
    (100, "Intl. \\"),
    (101, "Menu"),
    (224, "Left Ctrl"),
    (225, "Left Shift"),
    (226, "Left Alt"),
    (227, "Left Win"),
    (228, "Right Ctrl"),
    (229, "Right Shift"),
    (230, "Right Alt"),
    (231, "Right Win"),
];

pub fn key_name(usage: u8) -> String {
    KEYBOARD_KEYS
        .iter()
        .find(|(code, _)| *code == usage)
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| format!("Usage {usage:#04x}"))
}

pub const MOD_CTRL: u8 = 0b0000_0001;
pub const MOD_SHIFT: u8 = 0b0000_0010;
pub const MOD_ALT: u8 = 0b0000_0100;
pub const MOD_WIN: u8 = 0b0000_1000;

pub fn modifiers_label(modifiers: u8) -> String {
    let mut parts = Vec::new();
    if modifiers & MOD_CTRL != 0 {
        parts.push("Ctrl");
    }
    if modifiers & MOD_SHIFT != 0 {
        parts.push("Shift");
    }
    if modifiers & MOD_ALT != 0 {
        parts.push("Alt");
    }
    if modifiers & MOD_WIN != 0 {
        parts.push("Win");
    }
    parts.join("+")
}

impl fmt::Display for KeyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyAction::Default => write!(f, "Default"),
            KeyAction::Disabled => write!(f, "Disabled"),
            KeyAction::Mouse(button) => write!(f, "{}", button.name()),
            KeyAction::DpiCycle => write!(f, "DPI cycle"),
            KeyAction::DpiUp => write!(f, "DPI up"),
            KeyAction::DpiDown => write!(f, "DPI down"),
            KeyAction::Scroll(direction) => write!(f, "{}", direction.name()),
            KeyAction::Profile(index) => write!(f, "Profile {}", index + 1),
            KeyAction::ProfileLoop => write!(f, "Next profile"),
            KeyAction::Keyboard { modifiers, usage } => {
                let mods = modifiers_label(*modifiers);
                if mods.is_empty() {
                    write!(f, "{}", key_name(*usage))
                } else {
                    write!(f, "{}+{}", mods, key_name(*usage))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(value: &str) -> Vec<u8> {
        value
            .split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn battery_request_matches_capture() {
        let frame = Request::id(CommandId::GetBatteryLevel).encode().unwrap();
        // Captured from a 373b:1216 receiver (vendor frame, checksum included).
        assert_eq!(&frame[..9], &hex("08 7d 72 02 00 01 07 01 00")[..]);
    }

    #[test]
    fn checksum_covers_the_frame_tail() {
        let frame = Request::id(CommandId::GetBatteryLevel).encode().unwrap();
        assert_eq!(frame[1], checksum(&frame));
    }

    #[test]
    fn decodes_battery_reply() {
        let raw = hex(
            "08 72 00 05 00 07 01 43 a0 0f 00 00 00 00 00 00 00 00 00 00 00 00 00 \
             00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 \
             00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00",
        );
        let reply = Reply::decode(&raw).unwrap();
        assert!(!reply.is_error());
        assert_eq!(reply.command, CommandId::GetBatteryLevel.id());
        assert_eq!(reply.byte(), Some(67));
    }

    #[test]
    fn decodes_config_reply() {
        let raw = hex("08 72 00 15 00 09 11 00 00 00 02 00 05 01 00 00 1e 00 08 00 00 00");
        let reply = Reply::decode(&raw).unwrap();
        let config = DeviceConfig::decode(&reply.payload).unwrap();
        assert_eq!(config.polling_code, 0);
        assert_eq!(config.lift_off_level(), 6);
        assert!(config.motion_sync);
        assert!(!config.linear_correction);
        assert_eq!(config.sleep_seconds, 30);
        assert_eq!(config.debounce_ms, 8);
    }

    #[test]
    fn decodes_dpi_block_from_device() {
        // Raw addresses 1..=70 read from the A9 Plus NK.
        let block = hex(
            "01 08 90 01 90 01 00 00 ff 00 20 03 20 03 00 ff 00 00 40 06 40 06 ff 00 00 00 \
             80 0c 80 0c ff 00 ff 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 \
             00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00",
        );
        let decoded = DpiBlock::decode(&block).unwrap();
        assert_eq!(decoded.stage_count, 8);
        assert_eq!(decoded.current_index, 1);
        let enabled = decoded.enabled();
        assert_eq!(enabled.len(), 4);
        assert_eq!(enabled[0].x, 400);
        assert_eq!(enabled[1].x, 800);
        assert_eq!(enabled[2].x, 1600);
        assert_eq!(enabled[3].x, 3200);
        assert_eq!(decoded.active().unwrap().x, 800);
    }

    #[test]
    fn key_records_round_trip() {
        let actions = [
            KeyAction::Default,
            KeyAction::Disabled,
            KeyAction::Mouse(MouseButton::Forward),
            KeyAction::DpiCycle,
            KeyAction::Scroll(ScrollDirection::Left),
            KeyAction::Profile(2),
            KeyAction::Keyboard {
                modifiers: MOD_CTRL | MOD_SHIFT,
                usage: 41,
            },
        ];
        for action in actions {
            assert_eq!(KeyAction::from_record(&action.to_record()), action);
        }
    }

    #[test]
    fn button_payload_matches_vendor_wire_layout() {
        // Keyboard: [index, class, modifier, keycode_lo, keycode_hi]
        let payload = set_button_payload(
            3,
            KeyAction::Keyboard {
                modifiers: MOD_CTRL,
                usage: 4,
            },
            false,
        );
        assert_eq!(payload, vec![3, 3, 1, 4, 0]);

        // Mouse: [index, class, 0, mouse_value, 0]
        let payload = set_button_payload(1, KeyAction::Mouse(MouseButton::Right), false);
        assert_eq!(payload, vec![1, 1, 0, 1, 0]);

        // Everything else carries just its class.
        let payload = set_button_payload(5, KeyAction::DpiCycle, false);
        assert_eq!(payload, vec![5, 10, 0, 0, 0]);
    }

    #[test]
    fn lift_off_levels_round_trip() {
        for level in 1..=11u8 {
            let millimetres = lift_off_millimetres(level);
            assert_eq!(
                lift_off_level(millimetres),
                level,
                "{level} -> {millimetres:.1} mm"
            );
        }
    }

    #[test]
    fn dpi_payload_has_bgr_order() {
        let stage = DpiStage {
            x: 1600,
            y: 1600,
            red: 0x11,
            green: 0x22,
            blue: 0x33,
        };
        let payload = set_dpi_payload(2, &stage, true);
        assert_eq!(
            payload,
            vec![2, 0x40, 0x06, 0x40, 0x06, 0x33, 0x22, 0x11, 0, 1]
        );
    }
}
