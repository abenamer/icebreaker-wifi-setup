//! BLE client for communicating with Icebreaker Scout devices.

use anyhow::{anyhow, Context, Result};
use btleplug::api::{
    Central, CentralEvent, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use indicatif::{ProgressBar, ProgressStyle};
use std::time::Duration;
use tokio::time::timeout;
use tokio_stream::StreamExt;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::protocol::{self, AuthStatus, NetworkSlot, TestResult};

/// Timeout for BLE operations
const BLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout for WiFi connection test (longer due to network operations)
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A connected Icebreaker Scout device
pub struct ScoutDevice {
    peripheral: Peripheral,
    characteristics: DeviceCharacteristics,
}

/// Cached characteristic handles for the WiFi config service
struct DeviceCharacteristics {
    pin: Characteristic,
    auth_status: Characteristic,
    network_slots: Characteristic,
    test_connection: Characteristic,
    test_result: Characteristic,
    save: Characteristic,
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

        info!("Scanning for Icebreaker devices...");
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.cyan} {msg}")
                .unwrap(),
        );
        pb.set_message("Scanning for devices...");
        pb.enable_steady_tick(Duration::from_millis(100));

        adapter
            .start_scan(ScanFilter::default())
            .await
            .context("Failed to start BLE scan")?;

        // Look for devices advertising as "Icebreaker-XXXX"
        let peripheral = Self::find_icebreaker_device(&adapter, &pb).await?;
        pb.finish_with_message("Device found!");

        info!("Connecting to device...");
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
        let scan_timeout = Duration::from_secs(30);

        timeout(scan_timeout, async {
            loop {
                let peripherals = adapter.peripherals().await?;
                for p in peripherals {
                    if let Some(props) = p.properties().await? {
                        if let Some(name) = &props.local_name {
                            if name.starts_with("Icebreaker-") {
                                pb.set_message(format!("Found: {}", name));
                                return Ok(p);
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .context("Scan timed out")?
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

        Ok(DeviceCharacteristics {
            pin: find_char(protocol::CHAR_PIN_UUID)?,
            auth_status: find_char(protocol::CHAR_AUTH_STATUS_UUID)?,
            network_slots: find_char(protocol::CHAR_NETWORK_SLOTS_UUID)?,
            test_connection: find_char(protocol::CHAR_TEST_CONNECTION_UUID)?,
            test_result: find_char(protocol::CHAR_TEST_RESULT_UUID)?,
            save: find_char(protocol::CHAR_SAVE_UUID)?,
        })
    }

    /// Authenticate with the device using the PIN displayed on screen
    pub async fn authenticate(&self, pin: &str) -> Result<AuthStatus> {
        let pin_bytes = pin.as_bytes();
        self.peripheral
            .write(&self.characteristics.pin, pin_bytes, WriteType::WithResponse)
            .await
            .context("Failed to send PIN")?;

        tokio::time::sleep(Duration::from_millis(200)).await;

        let status_bytes = self
            .peripheral
            .read(&self.characteristics.auth_status)
            .await
            .context("Failed to read auth status")?;

        AuthStatus::from_bytes(&status_bytes)
    }

    /// Read the current network slot configuration
    pub async fn read_network_slots(&self) -> Result<Vec<NetworkSlot>> {
        let data = self
            .peripheral
            .read(&self.characteristics.network_slots)
            .await
            .context("Failed to read network slots")?;

        NetworkSlot::parse_all(&data)
    }

    /// Write network slot configuration
    pub async fn write_network_slots(&self, slots: &[NetworkSlot]) -> Result<()> {
        let data = NetworkSlot::serialize_all(slots);
        self.peripheral
            .write(
                &self.characteristics.network_slots,
                &data,
                WriteType::WithResponse,
            )
            .await
            .context("Failed to write network slots")
    }

    /// Test connection to a specific network slot
    pub async fn test_connection(&self, slot_index: u8) -> Result<TestResult> {
        info!("Testing connection for slot {}...", slot_index);

        self.peripheral
            .write(
                &self.characteristics.test_connection,
                &[slot_index],
                WriteType::WithResponse,
            )
            .await
            .context("Failed to initiate connection test")?;

        // Poll for result (test takes time due to WiFi connect + HTTP request)
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.cyan} {msg}")
                .unwrap(),
        );
        pb.set_message("Testing WiFi connection...");
        pb.enable_steady_tick(Duration::from_millis(100));

        let result = timeout(TEST_TIMEOUT, async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let data = self
                    .peripheral
                    .read(&self.characteristics.test_result)
                    .await?;
                if let Some(result) = TestResult::from_bytes(&data)? {
                    return Ok::<_, anyhow::Error>(result);
                }
            }
        })
        .await
        .context("Connection test timed out")??;

        pb.finish_and_clear();
        Ok(result)
    }

    /// Save configuration to NVS and apply
    pub async fn save_and_apply(&self) -> Result<()> {
        self.peripheral
            .write(&self.characteristics.save, &[1], WriteType::WithResponse)
            .await
            .context("Failed to save configuration")
    }

    /// Disconnect from the device
    pub async fn disconnect(self) -> Result<()> {
        self.peripheral
            .disconnect()
            .await
            .context("Failed to disconnect")
    }
}
