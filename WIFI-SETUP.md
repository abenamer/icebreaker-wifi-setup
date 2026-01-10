# WiFi Setup Tool Plan

## Overview

A standalone desktop tool (`wifisetup.exe`) that allows end users to configure WiFi on Icebreaker Scout devices via Bluetooth, secured by a PIN displayed on the device screen.

## Architecture

### System Components

```
┌─────────────────────────────────────────────────────────────────────────┐
│                         Windows 11 Computer                              │
│  ┌───────────────────────────────────────────────────────────────────┐  │
│  │  wifisetup.exe (Rust binary)                                      │  │
│  │  ├─ BLE Client (btleplug crate)                                   │  │
│  │  ├─ CLI Interface (inquire + indicatif crates)                    │  │
│  │  └─ WiFi Config Protocol Handler                                  │  │
│  └───────────────────────────────────────────────────────────────────┘  │
│                              │                                           │
│                         Bluetooth LE                                     │
└──────────────────────────────┼──────────────────────────────────────────┘
                               │
┌──────────────────────────────┼──────────────────────────────────────────┐
│                              ▼                                           │
│  ┌───────────────────────────────────────────────────────────────────┐  │
│  │  ESP32 Scout Device                                               │  │
│  │  ├─ BLE GATT Server (esp-idf-svc bluetooth)                       │  │
│  │  ├─ WiFi Config Service (custom GATT profile)                     │  │
│  │  ├─ WiFi Driver (STA mode for testing/connecting)                 │  │
│  │  ├─ NVS Storage (credentials persist across reboots)              │  │
│  │  └─ Display Driver (shows PIN, status icons)                      │  │
│  └───────────────────────────────────────────────────────────────────┘  │
│                         ESP32-S3 / ESP32                                 │
└─────────────────────────────────────────────────────────────────────────┘
                               │
                          WiFi (test)
                               │
                               ▼
┌─────────────────────────────────────────────────────────────────────────┐
│  Icebreaker Backend                                                      │
│  ├─ GET https://icebreaker.nyc/ (connectivity probe)                    │
│  └─ Signed responses (for normal /status polling once enrolled)         │
└─────────────────────────────────────────────────────────────────────────┘
```

### ESP32 Side: BLE GATT Server

The ESP32 runs a **BLE peripheral** (GATT server) that advertises when in config mode.

```rust
// Conceptual structure - src/drivers/bluetooth.rs

pub struct WifiConfigService {
    // Service state
    pin: u32,                           // Random 4-digit PIN
    authenticated: bool,                // PIN verified?
    pin_attempts: u8,                   // Failed attempts (max 3)
    
    // Network config (mirrors NVS)
    slots: [NetworkSlot; 5],
    
    // Test state
    test_in_progress: bool,
    test_result: Option<TestResult>,
}

impl WifiConfigService {
    /// Called when client writes to PIN characteristic
    fn on_pin_write(&mut self, pin: &[u8]) -> AuthStatus { ... }
    
    /// Called when client writes to Test Connection characteristic
    fn on_test_connection(&mut self, slot: u8) -> Result<()> {
        // 1. Disconnect from current WiFi
        // 2. Connect to slot's network
      // 3. GET https://icebreaker.nyc/ (probe)
      // 4. Verify HTTP status is 200..299
        // 5. Reconnect to previous network
        // 6. Update test_result
    }
    
    /// Called when client writes to Save characteristic
    fn on_save(&mut self) -> Result<()> {
        // 1. Persist all slots to NVS
        // 2. Reconnect using priority order
    }
}
```

**Key behaviors:**
- Advertises as `Icebreaker-Setup` (current firmware behavior)
- Only accepts connections in config mode
- PIN authentication gates all read/write operations
- WiFi and BLE can coexist on ESP32 (shared radio, time-sliced)

### Windows Side: BLE Client

The `.exe` runs as a **BLE central** (GATT client) that discovers and connects to the device.

```rust
// Conceptual structure - tools/wifisetup/src/main.rs

#[tokio::main]
async fn main() -> Result<()> {
    // 1. Initialize BLE adapter
    let manager = Manager::new().await?;
    let adapter = manager.adapters().await?.into_iter().next()?;
    
    // 2. Scan for Icebreaker devices
    let device = scan_for_icebreaker(&adapter).await?;
    
    // 3. Connect and discover services
    device.connect().await?;
    device.discover_services().await?;
    
    // 4. Get WiFi Config service
    let service = find_wifi_config_service(&device)?;
    
    // 5. Authenticate with PIN
    let pin = prompt_pin()?;
    write_characteristic(&service.pin, pin).await?;
    let auth_status = read_characteristic(&service.auth_status).await?;
    
    // 6. Read existing config, prompt for changes, verify mobile hotspot
    // ...
    
    // 7. Save and disconnect
    write_characteristic(&service.save, &[1]).await?;
    device.disconnect().await?;
}
```

### Platform Support

| Platform    | Status   | BLE Crate      | Notes                          |
|-------------|----------|----------------|--------------------------------|
| Windows 11  | Primary  | `btleplug`     | Full support via WinRT         |
| Windows 10  | Likely   | `btleplug`     | Needs testing, may need updates|
| macOS       | Possible | `btleplug`     | CoreBluetooth backend          |
| Linux       | Possible | `btleplug`     | BlueZ backend (needs pairing?) |

> **Initial target: Windows 11 only.** Cross-platform can come later.

### Coexistence: WiFi + BLE on ESP32

The ESP32 has a **single 2.4GHz radio** shared between WiFi and Bluetooth. The chip handles time-slicing automatically, but there are tradeoffs:

| Concern            | Mitigation                                      |
|--------------------|-------------------------------------------------|
| Radio contention   | BLE is low-bandwidth; brief WiFi tests are fine |
| Connection drops   | WiFi test disconnects BLE temporarily? No—coex handles it |
| Power              | Config mode is user-initiated, short duration   |

**During verification test:**
1. BLE stays connected (low duty cycle)
2. WiFi STA connects to test network
3. HTTP request to backend (~1-2 seconds)
4. WiFi disconnects
5. BLE resumes full throughput

### Build & Distribution

**ESP32 firmware:**
```bash
# Built as part of normal Scout firmware
./scripts/build.sh atoms3 run

# BLE service compiles in, activates on ~2s button hold
```

**Windows tool:**
```bash
# Separate crate in tools/wifisetup/
cd tools/wifisetup
cargo build --release

# Output: target/release/wifisetup.exe (~5-10 MB)
```

**Distribution options:**
- Direct `.exe` download (simplest)
- MSI installer (if we need Start Menu shortcuts)
- Portable ZIP (exe + README)

### Dependencies

**ESP32 (`icebreaker-scout`):**
```toml
[dependencies]
esp-idf-svc = { version = "0.51", features = ["alloc", "std", "binstart"] }
esp32-nimble = "0.11.1"
```

**Windows (`wifisetup`):**
```toml
[dependencies]
btleplug = "0.11"              # Cross-platform BLE
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
anyhow = "1"
inquire = "0.7"                # Interactive CLI prompts
indicatif = "0.17"             # Progress bars
```

## Security Model

| Threat | Mitigation |
|--------|------------|
| Drive-by BLE attack | Attacker can't see PIN on display |
| Replay attack | Session timeout + PIN attempt limit (random PIN per session is TODO; current firmware uses a fixed PIN) |
| Brute force | 3 PIN attempts then locked (no explicit rate limiting yet) |
| Passive sniffing | PIN validates before WiFi creds sent |

## User Flow

1. User presses and holds button (~2 sec) → device enters config mode
2. Device displays 4-digit PIN on screen
3. User runs `wifisetup.exe` on computer
4. User selects device from scan list
5. User enters PIN shown on device display
6. Tool shows a post-auth menu:
   - View WiFi Settings
   - View Enrollment Certificate (**Admin needed**, shows a safe summary: IDs/flags only)
   - Change WiFi Settings
   - Change Enrollment (**Admin needed**)
7. If user chooses **Change WiFi Settings**:
   - Tool requires verifying the Mobile Hotspot slot first
   - User can edit additional networks
   - User sends **Save** → device saves credentials, then reboots
8. If user chooses **Change Enrollment** (admin flow):
   - Tool shows an enrollment URL (admin opens in browser)
   - Tool accepts a Confirmation Token and sends it to the device over BLE
   - Device verifies enrollment by contacting the backend and reports success/failure back over BLE
   - Tool sends a final "reboot ok" signal and the device reboots

## Network Slots

Note: the firmware storage layer supports multiple saved networks, but the current BLE setup protocol does not provide reliable per-slot read/write yet. Treat the slot UI below as a planned feature.

| Slot | Label    | Icon | Required | Use Case                        |
|------|----------|------|----------|---------------------------------|
| 1    | Mobile   | 📱   | **Yes + Verified** | Phone hotspot (emergency backup)|
| 2    | Home     | 🏠   | No       | Primary home network            |
| 3    | Work     | 💼   | No       | Office / secondary location     |
| 4    | Network 4| 📶   | No       | Backup                          |
| 5    | Network 5| 📶   | No       | Backup                          |

Device tries networks in order: Mobile → Home → Work → 4 → 5

> **Why Mobile first + verified?** During emergencies, home internet may be down. A phone hotspot is the most reliable fallback. We force verification to ensure it actually works before the user walks away.

### CLI Example

```
$ ./wifisetup

🔍 Scanning for Icebreaker devices...
   1. Icebreaker-A3B2 (signal: -45 dBm)

Select device [1]: 1
🔑 Enter PIN shown on device display: 8472
✓ PIN accepted!

📶 Current WiFi Configuration:

   📱 Mobile:   "iPhone-Alex" ✓ (verified)
   🏠 Home:     "MyHomeWiFi"
   💼 Work:     (not configured)
   📶 Net 4:    (not configured)
   📶 Net 5:    (not configured)

What would you like to do?
   1. Edit networks
   2. Clear all networks
   3. Exit without changes

Select [1-3]: 1

━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
📱 MOBILE HOTSPOT SETUP (Required)
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

⚠️  The mobile hotspot is your emergency backup.
    We need to verify it works before continuing.

1. Enable hotspot on your phone
2. Enter the hotspot details below:

   SSID: iPhone-Alex
   Password: ********

⏳ Testing connection to "iPhone-Alex"...
   ✓ WiFi connected (-52 dBm)
   ✓ Got IP: 172.20.10.3
   ✓ Backend reachable (180ms)
   ✓ Server signature valid

✓ Mobile hotspot verified!

━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
📶 ADDITIONAL NETWORKS (Optional)
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

🏠 Home Network [MyHomeWiFi]: NewHomeWiFi
   Password: ********

💼 Work Network [empty]: 
   [skipped]

📶 Network 4 [empty]: 
   [skipped]

📶 Network 5 [empty]: 
   [skipped]

⏳ Saving 2 networks...
✓ WiFi configured successfully!
  Reconnecting to "iPhone-Alex"...
✓ Ready!
```

### Verification Failure Flows

**WiFi Connection Failed:**
```
⏳ Testing connection to "iPhone-Alex"...
   ✗ WiFi connection failed

  Possible issues:
  • Hotspot not enabled on phone
  • Wrong password
  • Phone out of range

  [R] Retry  [E] Edit credentials  [Q] Quit
```

**WiFi OK, No Internet:**
```
⏳ Testing connection to "iPhone-Alex"...
   ✓ WiFi connected (-48 dBm)
   ✓ Got IP: 172.20.10.3
   ✗ Backend unreachable

  The hotspot connected but can't reach the alert server.
  Check that your phone has cellular data enabled.

  [R] Retry  [E] Edit credentials  [Q] Quit
```

**Captive Portal Detected:**
```
⏳ Testing connection to "iPhone-Alex"...
   ✓ WiFi connected (-45 dBm)
   ✓ Got IP: 192.168.1.100
   ✗ Server signature invalid (possible captive portal)

  The network requires login or is intercepting traffic.
  Use a different network.

  [R] Retry  [E] Edit credentials  [Q] Quit
```

**Success After Retry:**
```
Select: R

⏳ Testing connection to "iPhone-Alex"...
   ✓ WiFi connected (-52 dBm)
   ✓ Got IP: 172.20.10.3
   ✓ Backend reachable (180ms)
   ✓ Server signature valid

✓ Mobile hotspot verified!
```

## Display Assets (Icon-Based)

Uses icons instead of text to avoid translations and reduce flash usage.

### Required Files

```
static/media/
├── digits/
│   └── 0.raw ... 9.raw         # 28×44 RGB565 (10 files)
│
└── icons/
    ├── wifi_gear.raw           # Config mode header (32×32)
    ├── key.raw                 # PIN indicator (24×24)
    ├── clock.raw               # Countdown indicator (24×24)
    ├── check.raw               # Success (48×48)
    ├── x_mark.raw              # Failed (48×48)
    └── wifi_bars.raw           # Connecting animation (32×32)
```

### Asset Size Breakdown

| Asset              | Dimensions | Bytes (RGB565)       |
|--------------------|------------|----------------------|
| Digit (each)       | 28×44      | 2,464 bytes          |
| Digits (×10)       |            | **24,640 bytes**     |
| wifi_gear.raw      | 32×32      | 2,048 bytes          |
| key.raw            | 24×24      | 1,152 bytes          |
| clock.raw          | 24×24      | 1,152 bytes          |
| check.raw          | 48×48      | 4,608 bytes          |
| x_mark.raw         | 48×48      | 4,608 bytes          |
| wifi_bars.raw      | 32×32      | 2,048 bytes          |
| Icons (×6)         |            | **15,616 bytes**     |

### Firmware Size Impact

| Component              | Size       |
|------------------------|------------|
| BLE stack (Bluedroid)  | ~300 KB    |
| Digit assets (10)      | ~25 KB     |
| Icon assets (6)        | ~15 KB     |
| WiFi config service    | ~10 KB     |
| **Total addition**     | **~350 KB**|

Current firmware: ~1.2-1.5 MB → New total: ~1.6-1.9 MB

OTA slot size: 3.9 MB → **~2 MB headroom remaining** ✓

## Display States

```
┌──────────────────┐   ┌──────────────────┐   ┌──────────────────┐
│     [⚙️+📶]      │   │      [📶~]       │   │       [✓]        │
│                  │   │                  │   │                  │
│   🔑  8 4 7 2    │   │                  │   │                  │
│                  │   │                  │   │                  │
│   ⏱️  2:00       │   │                  │   │                  │
└──────────────────┘   └──────────────────┘   └──────────────────┘
    PIN Entry              Connecting             Success

┌──────────────────┐   ┌──────────────────┐
│       [✗]        │   │     🔑 + ✗       │
│                  │   │                  │
│                  │   │    2 left        │
│                  │   │                  │
│                  │   │                  │
└──────────────────┘   └──────────────────┘
     Failed              Wrong PIN
```

### Icon Meanings (Universal)

| Icon     | Meaning              |
|----------|----------------------|
| ⚙️ + 📶  | WiFi config mode     |
| 🔑       | Enter this PIN       |
| ⏱️       | Time remaining       |
| 📶 (ani) | Connecting...        |
| ✓        | Success              |
| ✗        | Failed               |
| 🔑 + ✗   | Wrong PIN            |


## Protocol Specification

### Service UUID
**UUID**: `00d0d6f4-5f40-4e4c-8b83-500000000000`

### Characteristics

All UUIDs are 128-bit and fixed. They share a common base (the Service UUID) with different final bytes.

| Characteristic Name | UUID | Type | Properties | Description |
|---------------------|------|------|------------|-------------|
| **PIN** | `00d0d6f4-5f40-4e4c-8b83-500000000001` | `u32` (LE) | Write | 4-digit PIN for authentication. |
| **Auth Status** | `00d0d6f4-5f40-4e4c-8b83-500000000002` | `u8` | Read, Notify | 0=Pending, 1=Authorized, 2=Failed, 3=Locked |
| **Network Count** | `00d0d6f4-5f40-4e4c-8b83-500000000003` | `u8` | Read | Reserved (present in GATT but not implemented yet). |
| **Active Slot** | `00d0d6f4-5f40-4e4c-8b83-500000000004` | `u8` | Read, Write | Slot selector (currently has limited effect; do not rely on per-slot SSID/password yet). |
| **SSID** | `00d0d6f4-5f40-4e4c-8b83-500000000005` | `String` (UTF-8) | Read, Write | SSID buffer for the next test/save (per-slot storage is TODO). Max 32 bytes. |
| **Password** | `00d0d6f4-5f40-4e4c-8b83-500000000006` | `String` (UTF-8) | Write | Password buffer for the next test/save (per-slot storage is TODO). Max 64 bytes. Write-only. |
| **Slot Status** | `00d0d6f4-5f40-4e4c-8b83-500000000007` | `u8` | Read | Reserved (present in GATT but not implemented yet). |
| **Test Command** | `00d0d6f4-5f40-4e4c-8b83-500000000008` | `u8` | Write | Write 1 to test the *Active Slot*. |
| **Test Result** | `00d0d6f4-5f40-4e4c-8b83-500000000009` | `u8` | Read, Notify | Result of the last test: 0=Pending, 1=Success, 2=Fail |
| **Clear Command** | `00d0d6f4-5f40-4e4c-8b83-50000000000A` | `u8` | Write | Reserved (present in GATT but not implemented yet). |
| **Save Command** | `00d0d6f4-5f40-4e4c-8b83-50000000000B` | `u8` | Write | Write 1 to save all changes and reboot/reconnect. |
| **Config Status** | `00d0d6f4-5f40-4e4c-8b83-50000000000C` | `u8` | Read, Notify | Latched device state for setup tooling (see table below) |
| **Enroll URL** | `00d0d6f4-5f40-4e4c-8b83-50000000000D` | `String` (UTF-8) | Read | Admin enrollment URL to open in a browser when `Config Status = Needs Enrollment`. |
| **Confirm Enrollment** | `00d0d6f4-5f40-4e4c-8b83-50000000000E` | `String` (UTF-8) | Write | Write the server-issued Enrollment Confirmation Token (pasted by an admin). |
| **Enrollment Result** | `00d0d6f4-5f40-4e4c-8b83-50000000000F` | `u8` | Read, Notify | Result of last confirmation attempt: 0=None/Pending, 1=Success, 2=Fail |
| **Enrollment Reboot OK** | `00d0d6f4-5f40-4e4c-8b83-500000000010` | `u8` | Write | Tool-controlled gate: write 1 to allow the device to reboot after successful enrollment. |
| **Enrollment Info** | `00d0d6f4-5f40-4e4c-8b83-500000000011` | `String` (UTF-8) | Read | Admin-facing summary of enrollment/provisioning state. Privacy-friendly: share only IDs/flags, not raw keys. |
| **Enrollment Reset** | `00d0d6f4-5f40-4e4c-8b83-500000000012` | `u8` | Write | Admin action: write 1 to request the device wipe server keys and return to `Needs Enrollment`. |

### Data Formats

**Integer Encoding:** Little Endian (LE).
**Strings:** UTF-8, not null-terminated unless specified.

**Confirm Enrollment token over BLE:** May be written in multiple chunks. The firmware concatenates writes until it receives a newline (`\n`) terminator. Total token length is capped (currently 4096 bytes).

### Status Codes (Test Result)

| Value | Meaning |
|-------|---------|
| 0     | Pending |
| 1     | Success |
| 2     | Fail    |

### Status Codes (Config Status)

This is a **latched** status byte stored in NVS so tools can explain what the device needs next.

| Value | Meaning |
|-------|---------|
| 0 | Ready |
| 1 | Needs Enrollment (unenrolled / unauthorized, e.g. invalid_signature) |
| 2 | Transient Error: Clock Skew (timestamp_out_of_skew) |
| 3 | Transient Error: Replay Detected (replay_detected) |
| 4 | Device Rejected |
| 5 | Device Revoked |

**Latch rules (priority):** Rejected/Revoked > Needs Enrollment > Transient > Ready.

**Unlatch rule:** Clears back to Ready only after a successful authenticated backend call
(HTTP 200 + server signature verified).

### Verification Steps (ESP32)

```
1. Disconnect from current WiFi (if any)
2. Connect to test network
3. Wait for DHCP lease
4. GET https://icebreaker.nyc/ (Probe homepage)
5. Verify HTTP status is 200..299
6. Reconnect to previous network (or stay in AP mode)
7. Report result via BLE
```

### Backend Verification

Minimal connectivity check:

- **URL:** `https://icebreaker.nyc/` (Base URL)
- **Method:** `GET`
- **Success:** HTTP 200-299
- **Failure:** Any other status code or connectivity error. No payload parsing required.

## Enrollment (Unenrolled Devices)

When a device can join WiFi but is not yet enrolled with the backend (common symptoms: backend `401` like `invalid_signature` / `unknown_device`), the device must still be discoverable by `wifisetup.exe` so an admin can complete enrollment.

### Device-Side Requirements (Firmware)

**Trigger:** When the device determines it is **unenrolled / unauthorized**, it must:

- Enter (or remain in) config mode so BLE advertising stays available.
- Persist `Config Status = Needs Enrollment` (latched in NVS) so tooling can explain next steps.
- Expose an **admin enrollment URL** over BLE (`Enroll URL` characteristic) so `wifisetup.exe` can show it for **copy/paste into a browser**.

**Enrollment URL format:**

- Base: `https://icebreaker.nyc/admin/enroll`
- Query: `?token=<ENROLLMENT_TOKEN_B64>`

This maps to the backend admin route `GET /admin/enroll` and is expected to require an authenticated admin session (WebAuthn). The admin should be able to paste the URL into a browser and authenticate using their NFC/WebAuthn security key.

Security note: even if someone intercepts the enrollment URL (and its token), they still cannot enroll the device unless they can authenticate as an admin (WebAuthn/NFC key). Separately, the device will only become enrolled after it receives and validates the server-issued Enrollment Confirmation Token, so possession of the URL alone is not sufficient.

Where `<ENROLLMENT_TOKEN_B64>` is the device-generated Enrollment Token, encoded as **Base64url (no padding)** of the JSON token payload.

Implementation note: the firmware already has the primitives for this ceremony:

- `SecurityInterface::generate_enrollment_token()` produces the device enrollment token.
- `SecurityInterface::confirm_enrollment(token)` validates the server’s confirmation token and pins the needed server public keys.

### Confirming Enrollment (via BLE)

Once an admin approves the device on the backend UI, they will receive an **Enrollment Confirmation Token**.

The BLE enrollment confirmation path should work even if the device’s internet access is intermittent, because the confirmation token contains everything needed to establish trust (server public key + endorsement signature).

Firmware behavior:

- Tool writes the confirmation token string to `Confirm Enrollment` (UTF-8).
- Device calls `SecurityInterface::confirm_enrollment(...)`.
- On success:
   - Clear the latched setup state (`Config Status = Ready`).
   - Reboot (or immediately attempt normal signed backend operation).
- On failure:
   - Keep `Config Status = Needs Enrollment` (do not clear).
   - Set `Enrollment Result = Fail` so tooling can show an actionable error.

### Tooling Notes (for wifi-setup repo)

This VS Code workspace is only specifying device-side behavior, but `wifisetup.exe` should:

- Detect `Config Status = Needs Enrollment` and present:
   - the enrollment URL to open (`Enroll URL`)
   - a prompt to paste the Enrollment Confirmation Token
- Only enable the “paste confirmation token” step when connected + authenticated over BLE.

### Protocol Flow

```
wifisetup.exe                                    ESP32
     │                                              │
     │──── Write PIN (..001) ──────────────────────▶│
     │◀─── Notify Auth Status (..002): 1 ───────────│
     │                                              │
     │  ┌─── Read existing config ───┐              │
     │  │                            │              │
     │──┼─ Read Network Count (..003) ─────────────▶│
     │◀─┼─ Count: 2 ─────────────────┼──────────────│
     │  │                            │              │
     │──┼─ Write Active Slot(..004): 0 ────────────▶│
     │──┼─ Read SSID (..005) ──────────────────────▶│
     │◀─┼─ SSID: "MyHomeWiFi" ───────┼──────────────│
     │──┼─ Read Slot Status (..007) ───────────────▶│
     │◀─┼─ Status: 2 (active) ───────┼──────────────│
     │  │                            │              │
     │──┼─ Write Active Slot (..004): 1 ───────────▶│
     │──┼─ Read SSID (..005) ──────────────────────▶│
     │◀─┼─ SSID: "iPhone-Alex" ──────┼──────────────│
     │  │                            │              │
     │  └────────────────────────────┘              │
     │                                              │
     │  ┌─── Write changes ──────────┐              │
     │  │                            │              │
     │──┼─ Write Active Slot (..004): 1 ───────────▶│
     │──┼─ Write SSID (..005): "NewHotspot" ───────▶│
     │──┼─ Write Password (..006): "pass" ─────────▶│
     │  │                            │              │
     │──┼─ Write Active Slot (..004): 2 ───────────▶│
     │──┼─ Write SSID (..005): "OfficeWiFi" ───────▶│
     │──┼─ Write Password (..006): "work" ─────────▶│
     │  │                            │              │
     │  └────────────────────────────┘              │
     │                                              │
     │──── Write Save (..00B): 1 ──────────────────▶│
     │                                              │
     │                [Display Update]              │
     │               [Wait 2 Seconds]               │
     │               [System Reboot]                │
     │                                              │
     │◀─── Disconnected (Expected) ─────────────────│
```
```

### NVS Storage Layout

```
nvs:
├── net0_ssid            # "MyHomeWiFi"
├── net0_pass            # "secret123"
├── net1_ssid            # "iPhone-Alex"
├── net1_pass            # "hotspot456"
├── net2_ssid            # (empty)
├── net2_pass            # (empty)
├── net3_ssid            # (empty)
├── net3_pass            # (empty)
├── net4_ssid            # (empty)
├── net4_pass            # (empty)
└── cfg_status           # u8 (Config Status latch)
```

## Implementation

### ESP32 Side

#### Files to Create/Modify

| File | Purpose |
|------|---------|
| `src/drivers/bluetooth.rs` | BLE GATT server, WiFi config service |
| `src/drivers/bluetooth_fsm.rs` | Config mode state machine |
| `src/app/config_mode.rs` | App-layer config mode logic |
| `src/traits/mod.rs` | Add `BluetoothDriver` trait |

#### Config Mode Triggers

- **Enter:** Button hold (~2 seconds)
- **Exit (success):** WiFi configured successfully
- **Exit (timeout):** 3 minutes with no activity
- **Exit (locked):** After 3 failed PIN attempts, the device enters a locked state (further config writes are ignored until the session ends). Note: explicit BLE disconnect on lockout is not implemented yet.

#### PIN Generation

Note: current firmware uses a fixed PIN (`1234`) while the random-PIN path is still TODO.

```rust
fn generate_pin() -> u32 {
    // 4-digit random PIN: 1000-9999
    let mut rng = EspRng::new();
    1000 + (rng.next_u32() % 9000)
}
```

### Desktop Side (`wifisetup.exe`)

#### Project Structure

```
tools/
└── wifisetup/
    ├── Cargo.toml
    ├── src/
    │   ├── main.rs          # CLI entry point
    │   ├── ble.rs           # BLE scanning and connection
    │   └── protocol.rs      # WiFi config protocol
    └── README.md
```

#### Dependencies

```toml
[package]
name = "wifisetup"
version = "0.1.0"
edition = "2021"

[dependencies]
btleplug = "0.11"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
anyhow = "1"
inquire = "0.7"           # Interactive prompts
indicatif = "0.17"        # Progress bars
```

#### CLI Flow

```
$ ./wifisetup

🔍 Scanning for Icebreaker devices...

   1. Icebreaker-A3B2 (signal: -45 dBm)
   2. Icebreaker-F7C1 (signal: -62 dBm)

Select device [1-2]: 1

🔗 Connecting to Icebreaker-A3B2...

🔑 Enter PIN shown on device display: 8472

✓ PIN accepted!

📶 Enter WiFi SSID: MyHomeNetwork
🔒 Enter WiFi Password: ********

⏳ Configuring WiFi...
   ████████████████████░░░░ 80%

✓ WiFi configured successfully!
  Device is now connected to "MyHomeNetwork"
```

## Timeouts & Limits

| Parameter | Value | Rationale |
|-----------|-------|-----------|
| Config mode timeout | 3 minutes | Long enough to type, short enough to be secure |
| PIN attempts | 3 | Prevents brute force |
| Lockout duration | Exit config mode | Must re-enter config mode to try again |
| PIN length | 4 digits | 1 in 3,000 chance to guess (with 3 attempts) |
| BLE connection timeout | 30 seconds | Handle connection issues |

## Error Handling

| Error | User Message | Recovery |
|-------|--------------|----------|
| Wrong PIN | "Incorrect PIN. X attempts remaining." | Retry |
| PIN locked | "Too many attempts. Press button to restart." | Re-enter config mode |
| WiFi failed | "Could not connect to network. Check credentials." | Re-enter SSID/password |
| BLE timeout | "Connection lost. Please try again." | Restart tool |
| Device not found | "No Icebreaker devices found. Is device in config mode?" | Enter config mode on device |

## Future Enhancements

- [ ] Web Bluetooth version for phones/tablets
- [ ] QR code on display instead of PIN (faster entry)
- [ ] Multiple saved networks with priority (storage exists; BLE slot management TODO)
- [ ] WiFi scan list from device (show available networks)
- [ ] Mobile app (iOS/Android)
- [ ] Read current network config (BLE reads/slot status TODO)
- [ ] Test connection before saving

## Open Questions

- Should we show WiFi networks the device can see, or just accept manual SSID entry? Manualentry should be allowed
- ~~Should PIN be 4-digit (easier) or 6-digit (more secure)?~~ → 4-digit (fits 128px display)
- ~~Do we need a "forget network" / "clear WiFi" function?~~ → Yes, Clear Slot characteristic
- Should the tool work on Linux/macOS or Windows-only initially? Windows-only initially
- Should device show which network it connected to on success screen? Yes
