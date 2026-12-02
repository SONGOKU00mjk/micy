//! Transport and high-level device operations over `/dev/hidraw*`.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::discovery::{self, DiscoveredDevice};
use crate::model::{self, Model};
use crate::protocol::*;

const DEFAULT_TIMEOUT: Duration = Duration::from_millis(900);
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);
/// A wireless mouse wakes on the first frame and can miss it, so reads are
/// attempted more than once before the app reports the link as asleep.
const ATTEMPTS: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HID I/O error: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("the mouse did not answer (it may be asleep, off, or out of range)")]
    Timeout,
    #[error("the mouse rejected command {0}")]
    Rejected(u8),
    #[error("no ATK configuration interface found")]
    NoDevice,
    #[error("the device did not answer the handshake")]
    NotResponding,
    #[error("the receiver reports that no mouse is linked")]
    MouseOffline,
    #[error("the device returned an incomplete {0} reply")]
    Incomplete(&'static str),
    #[error("the value is outside what this device accepts")]
    OutOfRange,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug)]
pub struct Identity {
    pub model: Model,
    pub cid: Option<u8>,
    pub mid: Option<u32>,
    pub firmware: Option<String>,
    pub dongle_firmware: Option<String>,
    pub link_code: Option<u8>,
    pub max_polling: u16,
    pub product: String,
}

impl Identity {
    pub fn model_name(&self) -> &'static str {
        self.model.name
    }

    /// Human name for the current link. NearLink firmware reports its dongle
    /// as the "wired 1K" code, so prefer the model flag for that case.
    pub fn link_name(&self) -> &'static str {
        match self.link_code {
            Some(2) if self.model.is_nearlink => "NearLink 1K",
            Some(code) => device_type_name(code),
            None if self.model.is_nearlink => "NearLink",
            None => "—",
        }
    }

    pub fn display_name(&self) -> String {
        if self.cid.is_some() {
            self.model.name.to_string()
        } else if !self.product.is_empty() {
            self.product.clone()
        } else {
            self.model.name.to_string()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub identity: Identity,
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    pub config: Option<DeviceConfig>,
    pub dpi: Option<DpiBlock>,
    pub buttons: [KeyAction; KEY_RECORD_COUNT],
    pub sensor_mode: Option<u8>,
    pub far_distance: Option<bool>,
    /// False when the receiver answers but the mouse itself is asleep. Every
    /// other field is then empty rather than stale.
    pub awake: bool,
}

pub struct Device {
    file: File,
    pub path: PathBuf,
    pub product: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub is_receiver: bool,
    pub mouse_target: Target,
    pub identity: Identity,
}

impl Device {
    /// Open one enumerated interface and complete the handshake.
    pub fn open(discovered: &DiscoveredDevice) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&discovered.path)?;

        let mut device = Self {
            file,
            path: discovered.path.clone(),
            product: discovered.name.clone(),
            vendor_id: discovered.vendor_id,
            product_id: discovered.product_id,
            is_receiver: false,
            mouse_target: Target::Device,
            identity: Identity {
                model: model::fallback(&discovered.name),
                cid: None,
                mid: None,
                firmware: None,
                dongle_firmware: None,
                link_code: None,
                max_polling: 1000,
                product: discovered.name.clone(),
            },
        };
        device.handshake()?;
        device.identity = device.read_identity()?;
        Ok(device)
    }

    /// Open the first configurable ATK interface.
    ///
    /// A sleeping wireless mouse is still a valid result: the dongle answers
    /// the handshake, so the app can show the device and ask the user to wake
    /// it. Only identity fields are missing in that case.
    pub fn connect_any() -> Result<Self> {
        let candidates = discovery::enumerate();
        if candidates.is_empty() {
            return Err(Error::NoDevice);
        }
        let mut last_error = Error::NoDevice;
        for candidate in &candidates {
            match Self::open(candidate) {
                Ok(device) => return Ok(device),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    fn handshake(&mut self) -> Result<()> {
        // A receiver answers the dongle-status command on target 0 even while
        // its mouse sleeps; a wired mouse answers a battery query instead.
        if let Ok(reply) = self.raw_exchange(
            Request::new(CommandId::GetDongleConnectStatus, Target::Device),
            PROBE_TIMEOUT,
        ) {
            self.is_receiver = true;
            self.mouse_target = Target::Mouse;
            if reply.byte() == Some(0) {
                // Linked status is reported but the mouse may still be asleep.
                // Keep going: identity reads will simply come back empty.
            }
            return Ok(());
        }

        if self
            .raw_exchange(
                Request::new(CommandId::GetBatteryLevel, Target::Device),
                PROBE_TIMEOUT,
            )
            .is_ok()
        {
            self.is_receiver = false;
            self.mouse_target = Target::Device;
            return Ok(());
        }

        if self
            .raw_exchange(
                Request::new(CommandId::GetBatteryLevel, Target::Mouse),
                PROBE_TIMEOUT,
            )
            .is_ok()
        {
            self.is_receiver = true;
            self.mouse_target = Target::Mouse;
            return Ok(());
        }

        Err(Error::NotResponding)
    }

    fn read_identity(&mut self) -> Result<Identity> {
        let mut model = model::fallback(&self.product);
        let mut cid = None;
        let mut mid = None;

        // Only the receiver answers while the mouse sleeps. Reading the
        // dongle version is still cheap and useful, so do that and stop.
        if !self.is_awake() {
            let dongle_firmware = if self.is_receiver {
                self.exchange(Request::new(CommandId::GetDongleVersion, Target::Device))
                    .ok()
                    .and_then(|reply| decode_version(&reply.payload))
            } else {
                None
            };
            return Ok(Identity {
                model,
                cid: None,
                mid: None,
                firmware: None,
                dongle_firmware,
                link_code: None,
                max_polling: 1000,
                product: self.product.clone(),
            });
        }

        let cid_reply = self
            .exchange(Request::new(CommandId::MouseCidMid, self.mouse_target).with_payload(vec![0]))
            .ok()
            .and_then(|reply| decode_cid_mid(&reply.payload));
        if let Some((c, m)) = cid_reply.filter(|(c, m)| *c != 0 || *m != 0) {
            cid = Some(c);
            mid = Some(m);
        } else if self.is_receiver {
            if let Some((c, m)) = self
                .exchange(
                    Request::new(CommandId::GetMouseCidMidDongle, Target::Device)
                        .with_payload(vec![0]),
                )
                .ok()
                .and_then(|reply| decode_cid_mid(&reply.payload))
                .filter(|(c, m)| *c != 0 || *m != 0)
            {
                cid = Some(c);
                mid = Some(m);
            }
        }

        if let (Some(c), Some(m)) = (cid, mid) {
            if let Some(found) = model::lookup(c, m) {
                model = found;
            }
        }

        let firmware = self
            .exchange(Request::new(CommandId::GetDeviceVersion, self.mouse_target))
            .ok()
            .and_then(|reply| decode_version(&reply.payload));

        let dongle_firmware = if self.is_receiver {
            self.exchange(Request::new(CommandId::GetDongleVersion, Target::Device))
                .ok()
                .and_then(|reply| decode_version(&reply.payload))
        } else {
            None
        };

        let link_code = self
            .exchange(Request::new(CommandId::GetDeviceType, self.mouse_target))
            .ok()
            .and_then(|reply| reply.byte());

        let link_max = link_code.and_then(device_type_max_polling).unwrap_or(1000);
        let max_polling = model.max_polling.min(link_max);

        Ok(Identity {
            model,
            cid,
            mid,
            firmware,
            dongle_firmware,
            link_code,
            max_polling,
            product: self.product.clone(),
        })
    }

    /// Re-run identification (after a reconnect or wake).
    pub fn refresh_identity(&mut self) -> Result<()> {
        self.identity = self.read_identity()?;
        Ok(())
    }

    // -- transport ---------------------------------------------------------

    fn raw_exchange(&self, request: Request, timeout: Duration) -> Result<Reply> {
        self.drain();
        let frame = request.encode()?;
        self.write_frame(&frame)?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Timeout);
            }
            match self.read_frame(remaining)? {
                Some(frame) => {
                    let Ok(reply) = Reply::decode(&frame) else {
                        continue;
                    };
                    if reply.command != request.command {
                        continue;
                    }
                    if reply.is_error() {
                        return Err(Error::Rejected(request.command));
                    }
                    return Ok(reply);
                }
                None => continue,
            }
        }
    }

    fn write_frame(&self, frame: &[u8; REPORT_LEN]) -> Result<()> {
        let written =
            unsafe { libc::write(self.fd(), frame.as_ptr() as *const libc::c_void, REPORT_LEN) };
        if written < 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        if written as usize != REPORT_LEN {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::WriteZero,
                "short HID write",
            )));
        }
        Ok(())
    }

    fn read_frame(&self, timeout: Duration) -> Result<Option<[u8; REPORT_LEN]>> {
        let mut pollfd = libc::pollfd {
            fd: self.fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(&mut pollfd, 1, millis.max(0)) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(Error::Io(error));
        }
        if ready == 0 {
            return Ok(None);
        }
        let mut frame = [0u8; REPORT_LEN];
        let read = unsafe {
            libc::read(
                self.fd(),
                frame.as_mut_ptr() as *mut libc::c_void,
                REPORT_LEN,
            )
        };
        if read < 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
                _ => Err(Error::Io(error)),
            };
        }
        if read == 0 {
            return Ok(None);
        }
        Ok(Some(frame))
    }

    fn drain(&self) {
        for _ in 0..8 {
            match self.read_frame(Duration::ZERO) {
                Ok(Some(_)) => continue,
                _ => break,
            }
        }
    }

    fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    fn command(&self, id: CommandId) -> Result<Reply> {
        self.exchange(Request::new(id, self.mouse_target))
    }

    fn command_payload(&self, id: CommandId, payload: Vec<u8>) -> Result<Reply> {
        self.exchange(Request::new(id, self.mouse_target).with_payload(payload))
    }

    /// One request with a couple of retries. Wireless links routinely drop a
    /// frame right after the mouse wakes, and a dropped read is not an error.
    fn exchange(&self, request: Request) -> Result<Reply> {
        let mut last = Error::Timeout;
        for _ in 0..ATTEMPTS {
            match self.raw_exchange(request.clone(), DEFAULT_TIMEOUT) {
                Ok(reply) => return Ok(reply),
                Err(error @ (Error::Timeout | Error::Io(_))) => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    // -- reads -------------------------------------------------------------

    /// One cheap question that only the mouse can answer. The receiver stays
    /// responsive while the mouse sleeps, so a timeout here means the mouse is
    /// idle, not that the receiver is gone.
    pub fn is_awake(&self) -> bool {
        // Battery can be cached by the receiver, so ask for something only
        // the mouse's own firmware can produce.
        self.raw_exchange(
            Request::new(CommandId::GetCurrentMouseConfig, self.mouse_target),
            PROBE_TIMEOUT,
        )
        .is_ok()
    }

    pub fn battery(&self) -> Result<u8> {
        self.command(CommandId::GetBatteryLevel)?
            .byte()
            .ok_or(Error::Incomplete("battery"))
    }

    pub fn charging(&self) -> Result<bool> {
        Ok(self
            .command(CommandId::SetBatteryChargingStatus)?
            .byte()
            .ok_or(Error::Incomplete("charging"))?
            == 1)
    }

    pub fn config(&self) -> Result<DeviceConfig> {
        let reply = self.command(CommandId::GetCurrentMouseConfig)?;
        DeviceConfig::decode(&reply.payload).map_err(Error::from)
    }

    pub fn sensor_mode(&self) -> Result<u8> {
        self.read_address(74, 1)?
            .first()
            .copied()
            .ok_or(Error::Incomplete("sensor mode"))
    }

    pub fn far_distance(&self) -> Result<bool> {
        self.read_address(75, 1)?
            .first()
            .map(|value| *value == 1)
            .ok_or(Error::Incomplete("far distance"))
    }

    pub fn read_address(&self, address: u16, len: u8) -> Result<Vec<u8>> {
        let reply = self.command_payload(
            CommandId::GetAddressData,
            vec![(address & 0xff) as u8, (address >> 8) as u8, len],
        )?;
        let (_, _, data) =
            decode_address_data(&reply.payload).ok_or(Error::Incomplete("address"))?;
        Ok(data.to_vec())
    }

    pub fn dpi_block(&self) -> Result<DpiBlock> {
        let mut bytes = Vec::with_capacity(DPI_BLOCK_CHUNKS * DPI_BLOCK_CHUNK as usize);
        for address in DpiBlock::addresses() {
            let chunk = self.read_address(address, DPI_BLOCK_CHUNK as u8)?;
            if chunk.len() < DPI_BLOCK_CHUNK as usize {
                return Err(Error::Incomplete("DPI table"));
            }
            bytes.extend_from_slice(&chunk[..DPI_BLOCK_CHUNK as usize]);
        }
        DpiBlock::decode(&bytes).map_err(Error::from)
    }

    pub fn buttons(&self) -> Result<[KeyAction; KEY_RECORD_COUNT]> {
        let mut bytes = Vec::with_capacity(BUTTON_ADDRESSES.len() * 10);
        for address in BUTTON_ADDRESSES {
            let chunk = self.read_address(address, 10)?;
            if chunk.len() < 10 {
                return Err(Error::Incomplete("button table"));
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut actions = [KeyAction::Default; KEY_RECORD_COUNT];
        for (index, action) in actions.iter_mut().enumerate() {
            let record = &bytes[index * KEY_RECORD_LEN..(index + 1) * KEY_RECORD_LEN];
            let decoded = KeyAction::from_record(record);
            // An all-zero table is how an unmodified mouse reports: show the
            // firmware default rather than "nothing".
            *action = if decoded == KeyAction::Default {
                KeyAction::firmware_default(index)
            } else {
                decoded
            };
        }
        Ok(actions)
    }

    pub fn read_snapshot(&self) -> Result<Snapshot> {
        if !self.is_awake() {
            let mut buttons = [KeyAction::Default; KEY_RECORD_COUNT];
            for (index, action) in buttons.iter_mut().enumerate() {
                *action = KeyAction::firmware_default(index);
            }
            return Ok(Snapshot {
                identity: self.identity.clone(),
                battery: None,
                charging: None,
                config: None,
                dpi: None,
                buttons,
                sensor_mode: None,
                far_distance: None,
                awake: false,
            });
        }
        let battery = self.battery().ok();
        let charging = self.charging().ok();
        let config = self.config().ok();
        let dpi = self.dpi_block().ok();
        let buttons = self.buttons().unwrap_or_else(|_| {
            let mut defaults = [KeyAction::Default; KEY_RECORD_COUNT];
            for (index, action) in defaults.iter_mut().enumerate() {
                *action = KeyAction::firmware_default(index);
            }
            defaults
        });
        let sensor_mode = self.sensor_mode().ok();
        let far_distance = self.far_distance().ok();
        Ok(Snapshot {
            identity: self.identity.clone(),
            battery,
            charging,
            config,
            dpi,
            buttons,
            sensor_mode,
            far_distance,
            awake: true,
        })
    }

    // -- writes ------------------------------------------------------------

    pub fn set_polling(&self, hz: u16) -> Result<()> {
        if hz > self.identity.max_polling {
            return Err(Error::OutOfRange);
        }
        let code = polling_code_from_hz(hz).ok_or(Error::OutOfRange)?;
        self.command_payload(CommandId::SetReportRate, vec![code])?;
        Ok(())
    }

    pub fn set_dpi_stage(&self, index: u8, dpi: u16) -> Result<()> {
        if index as usize >= DPI_STAGES {
            return Err(Error::OutOfRange);
        }
        let mut block = self.dpi_block()?;
        let dpi = self.identity.model.sensor.clamp(dpi);
        let stage = &mut block.stages[index as usize];
        stage.x = dpi;
        stage.y = dpi;
        let enable = index == block.current_index;
        let payload = set_dpi_payload(index, stage, enable);
        self.command_payload(CommandId::SetDpi, payload)?;
        Ok(())
    }

    pub fn set_active_stage(&self, index: u8) -> Result<()> {
        let block = self.dpi_block()?;
        let stage = *block.stages.get(index as usize).ok_or(Error::OutOfRange)?;
        if !stage.is_configured() {
            return Err(Error::OutOfRange);
        }
        let payload = set_dpi_payload(index, &stage, true);
        self.command_payload(CommandId::SetDpi, payload)?;
        Ok(())
    }

    pub fn set_lift_off_level(&self, level: u8) -> Result<()> {
        if !(1..=11).contains(&level) {
            return Err(Error::OutOfRange);
        }
        self.command_payload(CommandId::SetSilentHeight, vec![0, level.saturating_sub(1)])?;
        Ok(())
    }

    pub fn set_debounce(&self, milliseconds: u8) -> Result<()> {
        if milliseconds > 20 {
            return Err(Error::OutOfRange);
        }
        self.command_payload(CommandId::SetStabilizationTime, vec![milliseconds])?;
        Ok(())
    }

    pub fn set_sleep(&self, seconds: u16) -> Result<()> {
        if seconds < 30 {
            return Err(Error::OutOfRange);
        }
        self.command_payload(
            CommandId::SetSensorSleepTime,
            vec![(seconds & 0xff) as u8, (seconds >> 8) as u8],
        )?;
        Ok(())
    }

    pub fn set_motion_sync(&self, enabled: bool) -> Result<()> {
        self.command_payload(CommandId::SetMotionSync, vec![u8::from(enabled)])?;
        Ok(())
    }

    pub fn set_ripple_control(&self, enabled: bool) -> Result<()> {
        self.command_payload(CommandId::SetRippleControl, vec![u8::from(enabled)])?;
        Ok(())
    }

    pub fn set_angle_snapping(&self, enabled: bool) -> Result<()> {
        self.command_payload(CommandId::SetLinearCorrection, vec![u8::from(enabled)])?;
        Ok(())
    }

    pub fn set_far_distance(&self, enabled: bool) -> Result<()> {
        if !self.identity.model.far_distance {
            return Err(Error::OutOfRange);
        }
        self.command_payload(CommandId::SetFarDistance, vec![u8::from(enabled)])?;
        Ok(())
    }

    pub fn set_sensor_mode(&self, code: u8) -> Result<()> {
        if code == 5 && !self.identity.model.athletics_max {
            return Err(Error::OutOfRange);
        }
        if !SENSOR_MODES.iter().any(|(c, _)| *c == code) {
            return Err(Error::OutOfRange);
        }
        self.command_payload(CommandId::SetSensorModel, vec![code])?;
        Ok(())
    }

    pub fn set_button(&self, index: u8, action: KeyAction, is_default: bool) -> Result<()> {
        if index as usize >= KEY_RECORD_COUNT {
            return Err(Error::OutOfRange);
        }
        self.command_payload(
            CommandId::SetButtonKey,
            set_button_payload(index, action, is_default),
        )?;
        Ok(())
    }

    pub fn set_profile(&self, index: u8) -> Result<()> {
        if index >= self.identity.model.profiles {
            return Err(Error::OutOfRange);
        }
        self.command_payload(CommandId::SetCurrentMouseConfig, vec![index])?;
        Ok(())
    }

    /// Verify that the key table holds the record we just wrote.
    pub fn confirm_button(&self, index: u8) -> Result<KeyAction> {
        let buttons = self.buttons()?;
        Ok(buttons[index as usize])
    }
}
