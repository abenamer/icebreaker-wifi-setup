//! Interactive CLI for WiFi setup workflow.

use anyhow::{anyhow, Result};
use indicatif::{ProgressBar, ProgressStyle};
use inquire::{Confirm, Password, Select, Text};
use std::time::Duration;
use tracing::{error, info, warn};

use crate::ble::ScoutDevice;
use crate::protocol::{AuthStatus, NetworkSlot, TestResult};

/// Run the main CLI workflow
pub async fn run() -> Result<()> {
    println!("\n🧊 Icebreaker WiFi Setup Tool\n");
    println!("This tool configures WiFi credentials on your Icebreaker Scout device.");
    println!("Make sure your device is in config mode (long-press the button).\n");

    // Step 1: Discover and connect to device
    let device = ScoutDevice::discover_and_connect().await?;
    info!("Connected to device");

    // Step 2: Authenticate with PIN
    let auth_result = authenticate_with_device(&device).await;
    if let Err(e) = auth_result {
        error!("Authentication failed: {}", e);
        device.disconnect().await?;
        return Err(e);
    }

    // Step 3: Main configuration menu
    let result = configuration_menu(&device).await;

    // Always disconnect cleanly
    device.disconnect().await?;

    result
}

/// Prompt for PIN and authenticate
async fn authenticate_with_device(device: &ScoutDevice) -> Result<()> {
    println!("📱 Look at your Scout device screen for a 4-digit PIN.\n");

    for attempt in 1..=3 {
        let pin = Text::new("Enter PIN:")
            .with_help_message("4-digit PIN shown on device")
            .prompt()?;

        if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            println!("⚠️  PIN must be exactly 4 digits\n");
            continue;
        }

        match device.authenticate(&pin).await? {
            AuthStatus::Authenticated => {
                println!("✅ Authenticated successfully!\n");
                return Ok(());
            }
            AuthStatus::WrongPin { remaining_attempts } => {
                println!(
                    "❌ Wrong PIN. {} attempts remaining.\n",
                    remaining_attempts
                );
            }
            AuthStatus::Locked => {
                return Err(anyhow!(
                    "Device locked due to too many failed attempts. Please restart the device."
                ));
            }
            AuthStatus::Unauthenticated => {
                println!("⚠️  Authentication failed, please try again.\n");
            }
        }
    }

    Err(anyhow!("Too many failed PIN attempts"))
}

/// Main configuration menu loop
async fn configuration_menu(device: &ScoutDevice) -> Result<()> {
    loop {
        let choices = vec![
            "📋 View current WiFi configuration",
            "➕ Add/edit a network",
            "🧪 Test a network connection",
            "💾 Save and exit",
            "❌ Exit without saving",
        ];

        let selection = Select::new("What would you like to do?", choices).prompt()?;

        match selection {
            "📋 View current WiFi configuration" => {
                view_configuration(device).await?;
            }
            "➕ Add/edit a network" => {
                add_edit_network(device).await?;
            }
            "🧪 Test a network connection" => {
                test_network(device).await?;
            }
            "💾 Save and exit" => {
                if Confirm::new("Save configuration to device?")
                    .with_default(true)
                    .prompt()?
                {
                    device.save_and_apply().await?;
                    println!("✅ Configuration saved! Device will reconnect to WiFi.\n");
                }
                break;
            }
            "❌ Exit without saving" => {
                if Confirm::new("Exit without saving changes?")
                    .with_default(false)
                    .prompt()?
                {
                    println!("👋 Exiting without saving.\n");
                    break;
                }
            }
            _ => {}
        }
    }

    Ok(())
}

/// Display current network configuration
async fn view_configuration(device: &ScoutDevice) -> Result<()> {
    let slots = device.read_network_slots().await?;

    println!("\n📶 Current WiFi Configuration:\n");
    println!("┌──────┬────────────────────────────────┬──────────┬─────────┐");
    println!("│ Slot │ SSID                           │ Priority │ Hotspot │");
    println!("├──────┼────────────────────────────────┼──────────┼─────────┤");

    for slot in &slots {
        if slot.configured {
            println!(
                "│ {:4} │ {:30} │ {:8} │ {:7} │",
                slot.index + 1,
                truncate_str(&slot.ssid, 30),
                slot.priority,
                if slot.is_hotspot { "Yes" } else { "No" }
            );
        } else {
            println!("│ {:4} │ {:30} │ {:8} │ {:7} │", slot.index + 1, "(empty)", "-", "-");
        }
    }

    println!("└──────┴────────────────────────────────┴──────────┴─────────┘\n");

    Ok(())
}

/// Add or edit a network in a slot
async fn add_edit_network(device: &ScoutDevice) -> Result<()> {
    let mut slots = device.read_network_slots().await?;

    // Choose slot
    let slot_choices: Vec<String> = slots
        .iter()
        .map(|s| {
            if s.configured {
                format!("Slot {} - {}", s.index + 1, s.ssid)
            } else {
                format!("Slot {} - (empty)", s.index + 1)
            }
        })
        .collect();

    let slot_selection = Select::new("Select slot to configure:", slot_choices).prompt()?;
    let slot_index: usize = slot_selection
        .chars()
        .nth(5)
        .and_then(|c| c.to_digit(10))
        .map(|n| (n - 1) as usize)
        .unwrap_or(0);

    // Get network details
    let ssid = Text::new("WiFi network name (SSID):")
        .with_help_message("The name of your WiFi network")
        .prompt()?;

    let password = Password::new("WiFi password:")
        .with_help_message("Leave empty for open networks")
        .without_confirmation()
        .prompt()?;

    let is_hotspot = Confirm::new("Is this a mobile hotspot?")
        .with_default(false)
        .with_help_message("Mobile hotspots get special handling for geolocation")
        .prompt()?;

    let priority = Select::new(
        "Priority (1 = try first):",
        vec!["1", "2", "3", "4", "5"],
    )
    .prompt()?
    .parse::<u8>()?;

    // Update slot
    slots[slot_index] = NetworkSlot {
        index: slot_index as u8,
        configured: true,
        ssid,
        password,
        priority,
        is_hotspot,
    };

    // Write back
    device.write_network_slots(&slots).await?;
    println!("✅ Slot {} updated (not yet saved to device)\n", slot_index + 1);

    Ok(())
}

/// Test connection to a configured network
async fn test_network(device: &ScoutDevice) -> Result<()> {
    let slots = device.read_network_slots().await?;

    let configured_slots: Vec<&NetworkSlot> = slots.iter().filter(|s| s.configured).collect();

    if configured_slots.is_empty() {
        println!("⚠️  No networks configured. Add a network first.\n");
        return Ok(());
    }

    let choices: Vec<String> = configured_slots
        .iter()
        .map(|s| format!("Slot {} - {}", s.index + 1, s.ssid))
        .collect();

    let selection = Select::new("Select network to test:", choices).prompt()?;
    let slot_index: u8 = selection
        .chars()
        .nth(5)
        .and_then(|c| c.to_digit(10))
        .map(|n| (n - 1) as u8)
        .unwrap_or(0);

    println!("\n🔄 Testing connection...\n");
    println!("   This will:");
    println!("   1. Connect to the WiFi network");
    println!("   2. Contact the Icebreaker server");
    println!("   3. Verify the response signature\n");

    let result = device.test_connection(slot_index).await?;

    match result {
        TestResult::Success { rssi, latency_ms } => {
            println!("✅ Connection test PASSED!");
            println!("   Signal strength: {} dBm", rssi);
            println!("   Server latency: {} ms\n", latency_ms);
        }
        TestResult::WifiConnectFailed => {
            println!("❌ Failed to connect to WiFi network.");
            println!("   Check the password and make sure the network is in range.\n");
        }
        TestResult::BackendUnreachable => {
            println!("⚠️  Connected to WiFi but couldn't reach Icebreaker server.");
            println!("   The network may not have internet access.\n");
        }
        TestResult::SignatureInvalid => {
            println!("🚨 WARNING: Response signature invalid!");
            println!("   This may indicate a captive portal or man-in-the-middle.");
            println!("   Do NOT use this network for Icebreaker alerts.\n");
        }
        TestResult::InProgress => {
            println!("⏳ Test still in progress (this shouldn't happen)\n");
        }
    }

    Ok(())
}

/// Truncate a string to max length with ellipsis
fn truncate_str(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        format!("{:width$}", s, width = max_len)
    } else {
        format!("{}...", &s[..max_len - 3])
    }
}
