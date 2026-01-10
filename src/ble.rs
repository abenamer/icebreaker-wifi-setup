//! BLE client for communicating with Icebreaker Scout devices.

use anyhow::{anyhow, Context, Result};
use btleplug::api::{
    Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use indicatif::{ProgressBar, ProgressStyle};
use rust_i18n::t;
use std::collections::HashSet;
use std::time::Duration;
use tokio::time::timeout;
use tracing::{debug, info};
use uuid::Uuid;

use crate::protocol::{
    self, AuthStatus, ConfigStatus, EnrollmentResult, SlotStatus, TestResult, TestStatusCode,
};

/// Timeout for WiFi connection test (longer due to network operations)
const TEST_TIMEOUT: Duration = Duration::from_secs(60);

/// A connected Icebreaker Scout device
pub struct ScoutDevice {
    peripheral: Peripheral,
    characteristics: DeviceCharacteristics,
}

/// Cached characteristic handles for the WiFi config service
#[allow(dead_code)]
struct DeviceCharacteristics {
    pin: Characteristic,
    auth_status: Characteristic,
    network_count: Characteristic,
    active_slot: Characteristic,
    ssid: Characteristic,
    password: Characteristic,
    slot_status: Characteristic,
    test_command: Characteristic,
    test_result: Characteristic,
    clear_command: Characteristic,
    save_command: Characteristic,
    config_status: Option<Characteristic>,
    enroll_url: Option<Characteristic>,
    confirm_enrollment: Option<Characteristic>,
    enrollment_result: Option<Characteristic>,
    enrollment_reboot_ok: Option<Characteristic>,
    enrollment_info: Option<Characteristic>,
    enrollment_reset: Option<Characteristic>,

    quiet_mode: Option<Characteristic>,
    wipe_settings: Option<Characteristic>,
}

impl ScoutDevice {
    /// Scan for and connect to an Icebreaker Scout device
    pub async fn discover_and_connect() -> Result<Self> {
        let manager = Manager::new().await.context("Failed to initialize BLE")?;
        let adapters = manager.adapters().await.context("No BLE adapters found")?;
        let adapter = adapters
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("No BLE adapter available"))?;

        info!("{}", t!("scanning"));
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.cyan} {msg}")
                .unwrap(),
        );
        pb.set_message(t!("scanning"));
        pb.enable_steady_tick(Duration::from_millis(100));

        adapter
            .start_scan(ScanFilter::default())
            .await
            .context("Failed to start BLE scan. Is Bluetooth enabled?")?;

        // Look for devices advertising as "Icebreaker-XXXX"
        let peripheral = Self::find_icebreaker_device(&adapter, &pb).await?;
        pb.finish_with_message(t!("device_found"));

        info!("{}", t!("connecting"));
        peripheral
            .connect()
            .await
            .context("Failed to connect to device")?;

        peripheral
            .discover_services()
            .await
            .context("Failed to discover services")?;

        let characteristics = Self::find_characteristics(&peripheral)?;

        Ok(Self {
            peripheral,
            characteristics,
        })
    }

    /// Find an Icebreaker device from scan results
    async fn find_icebreaker_device(adapter: &Adapter, pb: &ProgressBar) -> Result<Peripheral> {
        let scan_timeout = Duration::from_secs(60);
        let mut seen_ids = HashSet::new();

        timeout(scan_timeout, async {
            loop {
                let peripherals = adapter.peripherals().await?;
                for p in peripherals {
                    if seen_ids.contains(&p.id()) {
                        continue;
                    }

                    if let Some(props) = p.properties().await? {
                        let name = props.local_name.unwrap_or_else(|| "Unknown".to_string());
                        let address = p.address();

                        if seen_ids.len() < 200 {
                            pb.println(
                                t!("scan_discovered", name => name, address => address.to_string()),
                            );
                        }

                        seen_ids.insert(p.id());

                        // Windows/WinRT frequently reports no local_name, so don't rely on it.
                        // Prefer matching by our service UUID when available.
                        let advertises_wifi_service =
                            props.services.contains(&protocol::WIFI_CONFIG_SERVICE_UUID);

                        if name.starts_with("Icebreaker-") || advertises_wifi_service {
                            pb.set_message(t!("scan_found_target", name => name));
                            return Ok(p);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .context(t!("scan_timeout"))?
    }

    /// Locate the required GATT characteristics
    fn find_characteristics(peripheral: &Peripheral) -> Result<DeviceCharacteristics> {
        let services = peripheral.services();
        let service = services
            .iter()
            .find(|s| s.uuid == protocol::WIFI_CONFIG_SERVICE_UUID)
            .ok_or_else(|| anyhow!("WiFi config service not found on device"))?;

        let find_char = |uuid: Uuid| -> Result<Characteristic> {
            service
                .characteristics
                .iter()
                .find(|c| c.uuid == uuid)
                .cloned()
                .ok_or_else(|| anyhow!("Characteristic {} not found", uuid))
        };

        // Helper for optional characteristics
        let find_char_opt = |uuid: Uuid| -> Option<Characteristic> {
            service
                .characteristics
                .iter()
                .find(|c| c.uuid == uuid)
                .cloned()
        };

        Ok(DeviceCharacteristics {
            pin: find_char(protocol::CHAR_PIN_UUID)?,
            auth_status: find_char(protocol::CHAR_AUTH_STATUS_UUID)?,
            network_count: find_char(protocol::CHAR_NETWORK_COUNT_UUID)?,
            active_slot: find_char(protocol::CHAR_ACTIVE_SLOT_UUID)?,
            ssid: find_char(protocol::CHAR_SSID_UUID)?,
            password: find_char(protocol::CHAR_PASSWORD_UUID)?,
            slot_status: find_char(protocol::CHAR_SLOT_STATUS_UUID)?,
            test_command: find_char(protocol::CHAR_TEST_COMMAND_UUID)?,
            test_result: find_char(protocol::CHAR_TEST_RESULT_UUID)?,
            clear_command: find_char(protocol::CHAR_CLEAR_COMMAND_UUID)?,
            save_command: find_char(protocol::CHAR_SAVE_COMMAND_UUID)?,
            config_status: find_char_opt(protocol::CHAR_CONFIG_STATUS_UUID),
            enroll_url: find_char_opt(protocol::CHAR_ENROLL_URL_UUID),
            confirm_enrollment: find_char_opt(protocol::CHAR_CONFIRM_ENROLLMENT_UUID),
            enrollment_result: find_char_opt(protocol::CHAR_ENROLLMENT_RESULT_UUID),
            enrollment_reboot_ok: find_char_opt(protocol::CHAR_ENROLLMENT_REBOOT_OK_UUID),
            enrollment_info: find_char_opt(protocol::CHAR_ENROLLMENT_INFO_UUID),
            enrollment_reset: find_char_opt(protocol::CHAR_ENROLLMENT_RESET_UUID),

            quiet_mode: find_char_opt(protocol::CHAR_QUIET_MODE_UUID),
            wipe_settings: find_char_opt(protocol::CHAR_WIPE_SETTINGS_UUID),
        })
    }

    pub fn supports_quiet_mode(&self) -> bool {
        self.characteristics.quiet_mode.is_some()
    }

    pub fn supports_wipe_settings(&self) -> bool {
        self.characteristics.wipe_settings.is_some()
    }

    /// Read the device's quiet mode setting.
    pub async fn get_quiet_mode_enabled(&self) -> Result<bool> {
        let char_handle = self
            .characteristics
            .quiet_mode
            .as_ref()
            .ok_or_else(|| anyhow!("Device firmware does not support quiet mode"))?;

        let data = self
            .peripheral
            .read(char_handle)
            .await
            .context("Failed to read quiet mode")?;

        Ok(data.first().copied().unwrap_or(0) != 0)
    }

    /// Set quiet mode on the device (auth required).
    pub async fn set_quiet_mode_enabled(&self, enabled: bool) -> Result<()> {
        let char_handle = self
            .characteristics
            .quiet_mode
            .as_ref()
            .ok_or_else(|| anyhow!("Device firmware does not support quiet mode"))?;

        self.peripheral
            .write(
                char_handle,
                &[if enabled { 1u8 } else { 0u8 }],
                WriteType::WithResponse,
            )
            .await
            .context("Failed to write quiet mode")
    }

    /// Wipe device settings stored under the `icebreaker` NVS namespace.
    ///
    /// The device is expected to reboot; disconnect-like errors are treated as success.
    pub async fn request_wipe_settings(&self) -> Result<()> {
        let char_handle = self
            .characteristics
            .wipe_settings
            .as_ref()
            .ok_or_else(|| anyhow!("Device firmware does not support wiping settings"))?;

        let result = self
            .peripheral
            .write(char_handle, &[1u8], WriteType::WithResponse)
            .await;

        match result {
            Ok(_) => Ok(()),
            Err(e) => {
                let s = e.to_string();
                if s.contains("The object has been closed")
                    || s.contains("disconnect")
                    || s.contains("device not found")
                {
                    return Ok(());
                }
                Err(anyhow::Error::new(e).context("Failed to request settings wipe"))
            }
        }
    }

    /// Authenticate with the device using the PIN displayed on screen
    pub async fn authenticate(&self, pin: &str) -> Result<AuthStatus> {
        // Only take numeric characters, handle if user typed extraneous stuff?
        // But spec says 4-digit PIN. We'll send raw bytes of string.
        // Spec implies u32 LE, but example flow says "Write PIN (..001) ...".
        // Wait, spec says: `type: u32 (LE)`.
        // The previous implementation used bytes.
        // Let's parse the string to u32 and send LE bytes.

        // "8472" -> 8472 integer
        let pin_val = pin.parse::<u32>().context("PIN must be a number")?;

        self.peripheral
            .write(
                &self.characteristics.pin,
                &pin_val.to_le_bytes(),
                WriteType::WithResponse,
            )
            .await
            .context("Failed to send PIN")?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        self.get_auth_status().await
    }

    /// Read current authentication status
    pub async fn get_auth_status(&self) -> Result<AuthStatus> {
        let status_bytes = self
            .peripheral
            .read(&self.characteristics.auth_status)
            .await
            .context("Failed to read auth status")?;

        AuthStatus::from_bytes(&status_bytes)
    }

    /// Set the active slot for subsequent operations (0-4)
    pub async fn set_active_slot(&self, slot_index: u8) -> Result<()> {
        debug!("Setting active slot to {}", slot_index);
        if slot_index > 4 {
            return Err(anyhow!("Invalid slot index {}", slot_index));
        }
        self.peripheral
            .write(
                &self.characteristics.active_slot,
                &[slot_index],
                WriteType::WithResponse,
            )
            .await
            .context("Failed to set active slot")
    }

    /// Read status of the currently active slot
    pub async fn get_active_slot_status(&self) -> Result<SlotStatus> {
        debug!("Reading active slot status...");
        let data = self
            .peripheral
            .read(&self.characteristics.slot_status)
            .await
            .context("Failed to read slot status")?;

        debug!("Got slot status data: {:?}", data);
        if data.is_empty() {
            debug!("Received empty slot status, defaulting to SlotStatus::Empty");
            return Ok(SlotStatus::Empty);
        }
        SlotStatus::from_u8(data[0])
    }

    /// Read SSID of the currently active slot
    pub async fn get_active_slot_ssid(&self) -> Result<String> {
        debug!("Reading active slot SSID...");
        let data = self
            .peripheral
            .read(&self.characteristics.ssid)
            .await
            .context("Failed to read SSID")?;

        let ssid = String::from_utf8_lossy(&data).to_string();
        debug!("Got SSID: {}", ssid);
        Ok(ssid)
    }

    /// Write SSID to the currently active slot
    pub async fn write_active_slot_ssid(&self, ssid: &str) -> Result<()> {
        self.peripheral
            .write(
                &self.characteristics.ssid,
                ssid.as_bytes(),
                WriteType::WithResponse,
            )
            .await
            .context("Failed to write SSID")
    }

    /// Write Password to the currently active slot
    pub async fn write_active_slot_password(&self, password: &str) -> Result<()> {
        self.peripheral
            .write(
                &self.characteristics.password,
                password.as_bytes(),
                WriteType::WithResponse,
            )
            .await
            .context("Failed to write password")
    }

    /// Clear configuration of the currently active slot
    #[allow(dead_code)]
    pub async fn clear_active_slot(&self) -> Result<()> {
        self.peripheral
            .write(
                &self.characteristics.clear_command,
                &[1],
                WriteType::WithResponse,
            )
            .await
            .context("Failed to clear active slot")
    }

    /// Trigger a test on the currently active slot and wait for result
    pub async fn test_active_slot(&self) -> Result<TestResult> {
        debug!("Triggering connection test for active slot...");

        self.peripheral
            .write(
                &self.characteristics.test_command,
                &[1], // "Write 1 to test"
                WriteType::WithResponse,
            )
            .await
            .context("Failed to initiate connection test")?;

        // Poll for result
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.cyan} {msg}")
                .unwrap(),
        );
        pb.set_message("Testing WiFi connection (this may take up to 30s)...");
        pb.enable_steady_tick(Duration::from_millis(100));

        let result = timeout(TEST_TIMEOUT, async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let data = self
                    .peripheral
                    .read(&self.characteristics.test_result)
                    .await?;

                debug!("Polling result, got bytes: {:?}", data);

                match TestResult::from_bytes(&data) {
                    Ok(Some(result)) => return Ok::<_, anyhow::Error>(result),
                    Ok(None) => debug!("Test still pending..."),
                    Err(e) => {
                        debug!("Received invalid test result data (waiting): {}", e);
                        // Keep waiting
                    }
                }
            }
        })
        .await;

        pb.finish_and_clear();

        match result {
            Ok(inner_res) => inner_res.context("Failed to poll test result"),
            Err(_) => {
                // Timeout
                Ok(TestResult {
                    status: TestStatusCode::Timeout,
                    http_status: 0,
                    rssi: 0,
                    latency: 0,
                    ip: String::new(),
                })
            }
        }
    }

    /// Save configuration to NVS and reboot/reconnect
    pub async fn save_and_apply(&self) -> Result<()> {
        // We expect the device to reboot shortly after this command.
        // We use WriteType::WithResponse to ensure it got the command,
        // but if it disconnects immediately, we shouldn't panic.
        let result = self
            .peripheral
            .write(
                &self.characteristics.save_command,
                &[1],
                WriteType::WithResponse,
            )
            .await;

        match result {
            Ok(_) => Ok(()),
            Err(e) => {
                // If the error is related to disconnection, we assume success because the device is rebooting.
                let s = e.to_string();
                if s.contains("The object has been closed")
                    || s.contains("disconnect")
                    || s.contains("device not found")
                {
                    return Ok(());
                }
                Err(anyhow::Error::new(e).context("Failed to save configuration"))
            }
        }
    }

    /// Read global configuration status
    pub async fn get_config_status(&self) -> Result<ConfigStatus> {
        let char_handle = match &self.characteristics.config_status {
            Some(c) => c,
            None => {
                debug!("Config status characteristic not found, assuming Ready");
                return Ok(ConfigStatus::Ready);
            }
        };

        let data = self
            .peripheral
            .read(char_handle)
            .await
            .context("Failed to read config status")?;

        if data.is_empty() {
            return Ok(ConfigStatus::Ready); // Default
        }
        ConfigStatus::from_u8(data[0])
    }

    /// Read enrollment URL
    pub async fn get_enrollment_url(&self) -> Result<String> {
        let char_handle = self
            .characteristics
            .enroll_url
            .as_ref()
            .ok_or_else(|| anyhow!("Device does not support enrollment URL"))?;

        let data = self
            .peripheral
            .read(char_handle)
            .await
            .context("Failed to read enrollment URL")?;

        String::from_utf8(data).context("Invalid UTF-8 in enrollment URL")
    }

    /// Confirm enrollment by sending the token
    pub async fn confirm_enrollment(&self, token: &str) -> Result<()> {
        let char_handle = self
            .characteristics
            .confirm_enrollment
            .as_ref()
            .ok_or_else(|| anyhow!("Device does not support enrollment confirmation"))?;

        // Defensive: strip whitespace/newlines that can be introduced by copy/paste.
        // Newlines are especially problematic because the firmware uses a '\n' terminator.
        let token: String = token.chars().filter(|c| !c.is_whitespace()).collect();
        if token.is_empty() {
            return Err(anyhow!("Confirmation token is empty"));
        }

        // Windows/WinRT frequently rejects large attribute writes.
        // Send the token in small chunks, then a '\n' terminator.
        const CHUNK_SIZE: usize = 20; // safe default for MTU=23

        let mut payload = Vec::with_capacity(token.len() + 1);
        payload.extend_from_slice(token.as_bytes());
        payload.push(b'\n');

        for chunk in payload.chunks(CHUNK_SIZE) {
            self.peripheral
                .write(char_handle, chunk, WriteType::WithResponse)
                .await
                .context("Failed to write confirmation token")?;

            // Small delay to avoid overwhelming the stack.
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        Ok(())
    }

    /// Poll for enrollment result
    pub async fn poll_enrollment_result(&self) -> Result<EnrollmentResult> {
        let char_handle = self
            .characteristics
            .enrollment_result
            .as_ref()
            .ok_or_else(|| anyhow!("Device does not support enrollment result"))?;

        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ ")
                .template("{spinner:.green} {msg}")?,
        );
        pb.set_message("Confirming enrollment (server verification may take up to 2 minutes)...");
        pb.enable_steady_tick(Duration::from_millis(100));

        // The device may need to:
        // 1) validate the confirmation token
        // 2) connect to WiFi
        // 3) call the backend (/status) to verify provisioning
        // This can exceed 30s on some networks.
        let result = timeout(Duration::from_secs(120), async {
            loop {
                let data = self
                    .peripheral
                    .read(char_handle)
                    .await
                    .context("Failed to read enrollment result")?;

                if !data.is_empty() {
                    let status = EnrollmentResult::from_u8(data[0])?;
                    if status != EnrollmentResult::Pending {
                        return Ok(status);
                    }
                }

                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await;

        pb.finish_and_clear();

        match result {
             Ok(res) => res,
               Err(_) => Err(anyhow!("Enrollment confirmation timed out (device did not report success/failure within 2 minutes)")),
        }
    }

    /// Tell the device it is OK to reboot after a successful enrollment.
    ///
    /// Newer firmware waits for this to avoid rebooting while the tool is still
    /// printing instructions / before the user has read success.
    pub async fn enrollment_reboot_ok(&self) -> Result<()> {
        let Some(char_handle) = self.characteristics.enrollment_reboot_ok.as_ref() else {
            // Backward compatible: older devices don't have the reboot gate.
            return Ok(());
        };

        self.peripheral
            .write(char_handle, &[1u8], WriteType::WithResponse)
            .await
            .context("Failed to write enrollment reboot OK")
    }

    /// Request the device reboot (useful to exit config mode after provisioning).
    ///
    /// The firmware currently uses the same characteristic as the post-enrollment reboot gate.
    /// We treat disconnect-related errors as success because the reboot often drops the BLE link.
    pub async fn request_reboot(&self) -> Result<()> {
        let Some(char_handle) = self.characteristics.enrollment_reboot_ok.as_ref() else {
            return Err(anyhow!(
                "Device firmware does not support tool-triggered reboot"
            ));
        };

        let result = self
            .peripheral
            .write(char_handle, &[1u8], WriteType::WithResponse)
            .await;

        match result {
            Ok(_) => Ok(()),
            Err(e) => {
                // If the error is related to disconnection, we assume success because the device is rebooting.
                let s = e.to_string();
                if s.contains("The object has been closed")
                    || s.contains("disconnect")
                    || s.contains("device not found")
                {
                    return Ok(());
                }
                Err(anyhow::Error::new(e).context("Failed to request device reboot"))
            }
        }
    }

    /// Read a summary of enrollment/provisioning state (admin-facing).
    pub async fn get_enrollment_info(&self) -> Result<String> {
        let char_handle = self
            .characteristics
            .enrollment_info
            .as_ref()
            .ok_or_else(|| anyhow!("Device does not support enrollment info"))?;

        let data = self
            .peripheral
            .read(char_handle)
            .await
            .context("Failed to read enrollment info")?;

        Ok(String::from_utf8_lossy(&data).to_string())
    }

    /// Request the device wipe server keys and return to enrollment-required state.
    pub async fn request_enrollment_reset(&self) -> Result<()> {
        let char_handle = self
            .characteristics
            .enrollment_reset
            .as_ref()
            .ok_or_else(|| anyhow!("Device does not support enrollment reset"))?;

        self.peripheral
            .write(char_handle, &[1u8], WriteType::WithResponse)
            .await
            .context("Failed to request enrollment reset")
    }

    /// Disconnect from the device
    pub async fn disconnect(self) -> Result<()> {
        self.peripheral
            .disconnect()
            .await
            .context("Failed to disconnect")
    }
}
