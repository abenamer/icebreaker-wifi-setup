# Icebreaker WiFi Setup

A desktop tool to configure WiFi credentials on [Icebreaker Scout](https://github.com/abenamer/icebreaker-scout) devices via Bluetooth Low Energy (BLE).

## Overview

Scout devices need WiFi connectivity to receive emergency alerts. This tool provides a secure, user-friendly way to configure WiFi credentials without requiring technical knowledge of serial consoles or config files.

**Security model:**
- Device displays a 4-digit PIN on screen
- User enters PIN in this tool to authenticate
- All communication happens over encrypted BLE
- WiFi passwords are stored in device NVS (non-volatile storage)

## Features

- 📡 Automatic device discovery via BLE
- 🔐 PIN-based authentication
- 📶 Configure up to 5 WiFi networks with priority
- 📱 Mobile hotspot detection for geolocation handling
- 🧪 Test connections before saving
- ✅ Verify backend reachability and signature

## Requirements

- Windows 10/11 with Bluetooth LE support
- Icebreaker Scout device in config mode (long-press button)

## Installation

Download the latest `wifisetup.exe` from [Releases](https://github.com/abenamer/icebreaker-wifi-setup/releases).

Or build from source:

```bash
cargo build --release
# Output: target/release/icebreaker-wifi-setup.exe
```

## Usage

1. Put your Scout device in config mode (long-press button until screen shows PIN)
2. Run `wifisetup.exe`
3. Enter the 4-digit PIN shown on the device
4. Configure your WiFi networks
5. Test the connection
6. Save and exit

```
🧊 Icebreaker WiFi Setup Tool

This tool configures WiFi credentials on your Icebreaker Scout device.
Make sure your device is in config mode (long-press the button).

? Enter PIN: ****
✅ Authenticated successfully!

? What would you like to do?
> 📋 View current WiFi configuration
  ➕ Add/edit a network
  🧪 Test a network connection
  🔄 Reboot device
  💾 Save and exit
  ❌ Exit without saving
```

## Development

```bash
# Build debug
cargo build

# Build release
cargo build --release

# Run with logging
RUST_LOG=debug cargo run
```

## Protocol

The tool communicates with the Scout device using a custom BLE GATT service. See [WIFI-SETUP.md](https://github.com/abenamer/icebreaker-scout/blob/main/WIFI-SETUP.md) in the Scout repository for protocol details.

## License

MIT
