//! BLE GATT protocol definitions for WiFi configuration.
//!
//! These UUIDs and structures must match the ESP32 firmware implementation.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// =============================================================================
// GATT Service and Characteristic UUIDs
// =============================================================================

/// WiFi Configuration Service UUID
pub const WIFI_CONFIG_SERVICE_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000000);

/// PIN Authentication Characteristic (Write)
/// Client writes 4-digit PIN to authenticate
pub const CHAR_PIN_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000001);

/// Authentication Status Characteristic (Read/Notify)
/// Returns current auth state
pub const CHAR_AUTH_STATUS_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000002);

/// Network Count Characteristic (Read)
/// Number of configured networks (0-5)
pub const CHAR_NETWORK_COUNT_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000003);

/// Active Slot Characteristic (Read/Write)
/// Selects the current slot (0-4) for subsequent operations
pub const CHAR_ACTIVE_SLOT_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000004);

/// SSID Characteristic (Read/Write)
/// SSID of the Active Slot. Max 32 bytes.
pub const CHAR_SSID_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000005);

/// Password Characteristic (Write)
/// Password of the Active Slot. Max 64 bytes. Write-only.
pub const CHAR_PASSWORD_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000006);

/// Slot Status Characteristic (Read)
/// Status of Active Slot
pub const CHAR_SLOT_STATUS_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000007);

/// Test Command Characteristic (Write)
/// Write 1 to test the Active Slot
pub const CHAR_TEST_COMMAND_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000008);

/// Test Result Characteristic (Read/Notify)
/// Returns result of last connection test (JSON)
pub const CHAR_TEST_RESULT_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000009);

/// Clear Command Characteristic (Write)
/// Write 1 to clear the Active Slot
pub const CHAR_CLEAR_COMMAND_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000a);

/// Save Command Characteristic (Write)
/// Write 1 to persist config and reconnect
pub const CHAR_SAVE_COMMAND_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000b);

/// Config Status Characteristic (Read/Notify)
/// Global config state
pub const CHAR_CONFIG_STATUS_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000c);

/// Enroll URL Characteristic (Read)
/// Admin enrollment URL to open in browser
pub const CHAR_ENROLL_URL_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000d);

/// Confirm Enrollment Characteristic (Write)
/// Write the server-issued Enrollment Confirmation Token
pub const CHAR_CONFIRM_ENROLLMENT_UUID: Uuid =
    Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000e);

/// Enrollment Result Characteristic (Read/Notify)
/// Result of last confirmation attempt
pub const CHAR_ENROLLMENT_RESULT_UUID: Uuid =
    Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_50000000000f);

/// Enrollment Reboot OK Characteristic (Write)
/// Tool-controlled gate: write 1 after EnrollmentResult::Success to allow device reboot.
pub const CHAR_ENROLLMENT_REBOOT_OK_UUID: Uuid =
    Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000010);

/// Enrollment Info Characteristic (Read)
/// Read-only enrollment summary for admins (does NOT expose raw keys).
pub const CHAR_ENROLLMENT_INFO_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000011);

/// Enrollment Reset Characteristic (Write)
/// Write 1 to wipe server keys and force re-enrollment (admin action).
pub const CHAR_ENROLLMENT_RESET_UUID: Uuid =
    Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000012);

/// Quiet Mode Characteristic (Read/Write)
/// 0 = off, 1 = on
pub const CHAR_QUIET_MODE_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000013);

/// Wipe Settings Characteristic (Write)
/// Write 1 to wipe user settings stored under the `icebreaker` NVS namespace.
/// Device will reboot after wipe.
pub const CHAR_WIPE_SETTINGS_UUID: Uuid = Uuid::from_u128(0x00d0d6f4_5f40_4e4c_8b83_500000000014);

// =============================================================================
// Protocol Structures
// =============================================================================

/// Authentication status returned by device
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    /// Not yet authenticated
    Unauthenticated,
    /// PIN accepted, full access granted
    Authenticated,
    /// Wrong PIN, includes remaining attempts
    WrongPin { remaining_attempts: u8 },
    /// Too many failures, device locked
    Locked,
}

impl AuthStatus {
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        if data.is_empty() {
            return Err(anyhow!("Empty auth status"));
        }

        Ok(match data[0] {
            0 => Self::Unauthenticated,
            1 => Self::Authenticated,
            2 => Self::WrongPin {
                remaining_attempts: data.get(1).copied().unwrap_or(0),
            },
            3 => Self::Locked,
            other => return Err(anyhow!("Unknown auth status: {}", other)),
        })
    }
}

/// Status of a network slot
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotStatus {
    Empty = 0,
    Configured = 1,
    Verified = 2,
    Active = 3,
}

impl SlotStatus {
    pub fn from_u8(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Empty),
            1 => Ok(Self::Configured),
            2 => Ok(Self::Verified),
            3 => Ok(Self::Active),
            other => Err(anyhow!("Unknown slot status: {}", other)),
        }
    }
}

/// Status code for test results
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[repr(u8)]
pub enum TestStatusCode {
    Pending = 0,
    Success = 1,
    WiFiFailed = 2,
    NoIP = 3,
    DNSFailed = 4,
    HttpError = 5,
    // 6 was SignatureInvalid, now unused
    Timeout = 7,
}

impl From<u16> for TestStatusCode {
    fn from(value: u16) -> Self {
        match value {
            1 => Self::Success,
            2 => Self::WiFiFailed,
            3 => Self::NoIP,
            4 => Self::DNSFailed,
            5 => Self::HttpError,
            7 => Self::Timeout,
            _ => Self::Pending,
        }
    }
}

/// Result of a connection test
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TestResult {
    /// Status code
    #[serde(rename = "s")]
    pub status: TestStatusCode,
    /// HTTP Status Code (0 if not applicable)
    #[serde(rename = "h", default)]
    pub http_status: u16,
    /// RSSI in dBm
    #[serde(rename = "r")]
    pub rssi: i32,
    /// Latency in ms
    #[serde(rename = "l")]
    pub latency: u32,
    /// IP Address
    #[serde(rename = "i")]
    pub ip: String,
}

impl TestResult {
    /// Parse from BLE characteristic data (JSON)
    /// Returns None if test is still in progress (empty or status=0)
    pub fn from_bytes(data: &[u8]) -> Result<Option<Self>> {
        if data.is_empty() {
            return Ok(None);
        }

        // Try to parse JSON
        if let Ok(s) = std::str::from_utf8(data) {
            match serde_json::from_str::<TestResult>(s) {
                Ok(res) => {
                    if res.status == TestStatusCode::Pending {
                        return Ok(None);
                    } else {
                        return Ok(Some(res));
                    }
                }
                Err(_) => {
                    // JSON failed, try fallback to raw bytes below
                }
            }
        }

        // Fallback: Handle raw status codes (for backward compatibility or simple devices)
        if data.len() == 1 {
            let code = data[0] as u16;
            if code == 0 {
                return Ok(None);
            } // Pending
            return Ok(Some(TestResult {
                status: TestStatusCode::from(code),
                http_status: 0,
                rssi: 0,
                latency: 0,
                ip: String::from("unknown"),
            }));
        } else if data.len() == 2 {
            let code = u16::from_le_bytes([data[0], data[1]]);
            if code == 0 {
                return Ok(None);
            } // Pending
            return Ok(Some(TestResult {
                status: TestStatusCode::from(code),
                http_status: 0,
                rssi: 0,
                latency: 0,
                ip: String::from("unknown"),
            }));
        }

        // If we get here, it's neither valid JSON nor a recognized raw status
        // Construct a helpful error message
        let s = std::str::from_utf8(data).unwrap_or("<binary>");
        Err(anyhow!("Invalid test result format: {}", s))
    }
}

/// Global configuration status
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigStatus {
    Ready = 0,
    NeedsEnrollment = 1,
    ClockSkew = 2,
    ReplayDetected = 3,
    Rejected = 4,
    Revoked = 5,
    FullyProvisioned = 6,
}

impl ConfigStatus {
    pub fn from_u8(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Ready),
            1 => Ok(Self::NeedsEnrollment),
            2 => Ok(Self::ClockSkew),
            3 => Ok(Self::ReplayDetected),
            4 => Ok(Self::Rejected),
            5 => Ok(Self::Revoked),
            6 => Ok(Self::FullyProvisioned),
            other => Err(anyhow!("Unknown config status: {}", other)),
        }
    }
}

/// Enrollment result status
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrollmentResult {
    Pending = 0,
    Success = 1,
    Fail = 2,
}

impl EnrollmentResult {
    pub fn from_u8(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Pending),
            1 => Ok(Self::Success),
            2 => Ok(Self::Fail),
            other => Err(anyhow!("Unknown enrollment result: {}", other)),
        }
    }
}
