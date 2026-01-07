//! BLE GATT protocol definitions for WiFi configuration.
//!
//! These UUIDs and structures must match the ESP32 firmware implementation.

use anyhow::{anyhow, Result};
use uuid::Uuid;

// =============================================================================
// GATT Service and Characteristic UUIDs
// =============================================================================

/// WiFi Configuration Service UUID
/// Format: Custom 128-bit UUID for Icebreaker
pub const WIFI_CONFIG_SERVICE_UUID: Uuid =
    Uuid::from_u128(0x12345678_1234_5678_1234_567812345678);

/// PIN Authentication Characteristic (Write)
/// Client writes 4-digit PIN to authenticate
pub const CHAR_PIN_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_567812345679);

/// Authentication Status Characteristic (Read/Notify)
/// Returns current auth state
pub const CHAR_AUTH_STATUS_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_56781234567a);

/// Network Slots Characteristic (Read/Write)
/// Contains all 5 network slot configurations
pub const CHAR_NETWORK_SLOTS_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_56781234567b);

/// Test Connection Characteristic (Write)
/// Write slot index to trigger connection test
pub const CHAR_TEST_CONNECTION_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_56781234567c);

/// Test Result Characteristic (Read/Notify)
/// Returns result of last connection test
pub const CHAR_TEST_RESULT_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_56781234567d);

/// Save Characteristic (Write)
/// Write 0x01 to persist config and reconnect
pub const CHAR_SAVE_UUID: Uuid = Uuid::from_u128(0x12345678_1234_5678_1234_56781234567e);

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
            0x00 => Self::Unauthenticated,
            0x01 => Self::Authenticated,
            0x02 => Self::WrongPin {
                remaining_attempts: data.get(1).copied().unwrap_or(0),
            },
            0x03 => Self::Locked,
            other => return Err(anyhow!("Unknown auth status: {}", other)),
        })
    }
}

/// A single network configuration slot
#[derive(Debug, Clone, Default)]
pub struct NetworkSlot {
    /// Slot index (0-4)
    pub index: u8,
    /// Whether this slot is configured
    pub configured: bool,
    /// Network SSID (max 32 bytes)
    pub ssid: String,
    /// Network password (max 64 bytes, empty for open networks)
    pub password: String,
    /// Priority (1 = highest, 5 = lowest)
    pub priority: u8,
    /// Whether this is a mobile hotspot (special handling)
    pub is_hotspot: bool,
}

impl NetworkSlot {
    /// Maximum SSID length
    pub const MAX_SSID_LEN: usize = 32;
    /// Maximum password length
    pub const MAX_PASSWORD_LEN: usize = 64;
    /// Number of slots
    pub const SLOT_COUNT: usize = 5;

    /// Parse all slots from BLE characteristic data
    pub fn parse_all(data: &[u8]) -> Result<Vec<Self>> {
        // Format per slot: [configured:1][ssid_len:1][ssid:32][pass_len:1][pass:64][priority:1][is_hotspot:1]
        // Total per slot: 100 bytes
        const SLOT_SIZE: usize = 100;

        let mut slots = Vec::with_capacity(Self::SLOT_COUNT);

        for i in 0..Self::SLOT_COUNT {
            let offset = i * SLOT_SIZE;
            if offset + SLOT_SIZE > data.len() {
                // Remaining slots are unconfigured
                slots.push(NetworkSlot {
                    index: i as u8,
                    configured: false,
                    ..Default::default()
                });
                continue;
            }

            let chunk = &data[offset..offset + SLOT_SIZE];
            let configured = chunk[0] != 0;

            if !configured {
                slots.push(NetworkSlot {
                    index: i as u8,
                    configured: false,
                    ..Default::default()
                });
                continue;
            }

            let ssid_len = chunk[1] as usize;
            let ssid = String::from_utf8_lossy(&chunk[2..2 + ssid_len.min(32)]).to_string();

            let pass_len = chunk[34] as usize;
            let password = String::from_utf8_lossy(&chunk[35..35 + pass_len.min(64)]).to_string();

            let priority = chunk[99];
            let is_hotspot = chunk[99] != 0; // Reusing last byte for demo

            slots.push(NetworkSlot {
                index: i as u8,
                configured,
                ssid,
                password,
                priority,
                is_hotspot,
            });
        }

        Ok(slots)
    }

    /// Serialize all slots to BLE characteristic data
    pub fn serialize_all(slots: &[NetworkSlot]) -> Vec<u8> {
        const SLOT_SIZE: usize = 100;
        let mut data = vec![0u8; Self::SLOT_COUNT * SLOT_SIZE];

        for slot in slots {
            if slot.index as usize >= Self::SLOT_COUNT {
                continue;
            }

            let offset = slot.index as usize * SLOT_SIZE;
            data[offset] = if slot.configured { 1 } else { 0 };

            if slot.configured {
                let ssid_bytes = slot.ssid.as_bytes();
                let ssid_len = ssid_bytes.len().min(32);
                data[offset + 1] = ssid_len as u8;
                data[offset + 2..offset + 2 + ssid_len].copy_from_slice(&ssid_bytes[..ssid_len]);

                let pass_bytes = slot.password.as_bytes();
                let pass_len = pass_bytes.len().min(64);
                data[offset + 34] = pass_len as u8;
                data[offset + 35..offset + 35 + pass_len].copy_from_slice(&pass_bytes[..pass_len]);

                data[offset + 99] = slot.priority;
            }
        }

        data
    }
}

/// Result of a WiFi connection test
#[derive(Debug, Clone)]
pub enum TestResult {
    /// Test is still in progress
    InProgress,
    /// Successfully connected and verified backend
    Success {
        /// Signal strength (RSSI)
        rssi: i8,
        /// Round-trip time to backend in ms
        latency_ms: u16,
    },
    /// Failed to connect to WiFi
    WifiConnectFailed,
    /// Connected to WiFi but couldn't reach backend
    BackendUnreachable,
    /// Backend response signature invalid (possible captive portal)
    SignatureInvalid,
}

impl TestResult {
    /// Parse from BLE characteristic data
    /// Returns None if test is still in progress
    pub fn from_bytes(data: &[u8]) -> Result<Option<Self>> {
        if data.is_empty() {
            return Err(anyhow!("Empty test result"));
        }

        Ok(match data[0] {
            0x00 => None, // In progress
            0x01 => Some(Self::Success {
                rssi: data.get(1).map(|&b| b as i8).unwrap_or(0),
                latency_ms: u16::from_le_bytes([
                    data.get(2).copied().unwrap_or(0),
                    data.get(3).copied().unwrap_or(0),
                ]),
            }),
            0x02 => Some(Self::WifiConnectFailed),
            0x03 => Some(Self::BackendUnreachable),
            0x04 => Some(Self::SignatureInvalid),
            other => return Err(anyhow!("Unknown test result: {}", other)),
        })
    }
}
