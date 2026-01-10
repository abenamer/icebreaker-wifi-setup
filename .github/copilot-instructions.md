# Icebreaker WiFi Setup - AI Coding Instructions

## Project Overview

A Windows desktop CLI tool that configures WiFi credentials on Icebreaker Scout ESP32 devices via Bluetooth Low Energy (BLE).

## Architecture

- **Entry point**: `src/main.rs` - initializes logging and calls CLI workflow
- **BLE client**: `src/ble.rs` - device discovery, connection, GATT operations
- **Protocol**: `src/protocol.rs` - GATT UUIDs, message encoding/decoding
- **CLI**: `src/cli.rs` - interactive prompts using `inquire`

## Key Dependencies

- `btleplug` - Cross-platform BLE (uses WinRT on Windows)
- `tokio` - Async runtime
- `inquire` - Interactive CLI prompts
- `indicatif` - Progress bars and spinners
- `anyhow` - Error handling

## Development Guidelines

- Target Windows 11 primarily; cross-platform is future work
- Match GATT UUIDs and protocol with Scout firmware (`icebreaker-scout/src/drivers/bluetooth.rs`)
- Keep the binary small (~5-10 MB) by using LTO and stripping
- All user-facing text should be clear for non-technical users
- Test with actual Scout devices before releasing

## Building

```bash
cargo build --release
# Output: target/release/icebreaker-wifi-setup.exe
```

## Related Projects

- **icebreaker-scout**: ESP32 firmware (has the BLE server implementation)
- **icebreaker**: Backend server

## Protocol Notes

The BLE protocol is defined in `src/protocol.rs` and must stay in sync with the Scout firmware. Key points:

- Service UUID and characteristic UUIDs are placeholders - finalize with firmware
- Network slots: 5 slots, 100 bytes each
- PIN: 4 ASCII digits
- Test result polling: check every 1s until non-zero status byte
