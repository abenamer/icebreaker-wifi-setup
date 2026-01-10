//! Interactive CLI for WiFi setup workflow.

use anyhow::{anyhow, Result};
use inquire::{Confirm, Password, Select, Text};
use rust_i18n::t;
use std::collections::HashSet;
use tracing::{error, info};

use crate::ble::ScoutDevice;
use crate::protocol::{
    AuthStatus, ConfigStatus, EnrollmentResult, SlotStatus, TestResult, TestStatusCode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProvisioningState {
    NeedsConfiguration,
    NeedsWifiTest,
    NeedsEnrollment,
    PartiallyProvisioned,
    FullyProvisioned,
    ClockSkew,
    ReplayDetected,
    Rejected,
    Revoked,
}

fn enrollment_info_says_provisioned(info: &str) -> bool {
    let trimmed = info.trim();
    if trimmed.is_empty() {
        return false;
    }

    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return v
            .get("provisioned")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    }

    // Fallback for older/plain-text formats.
    let compact: String = trimmed.split_whitespace().collect();
    compact.contains("\"provisioned\":true") || compact.contains("provisioned:true")
}

async fn has_any_wifi_configured(device: &ScoutDevice) -> bool {
    for slot in 0u8..=4u8 {
        if device.set_active_slot(slot).await.is_err() {
            continue;
        }
        let ssid = device.get_active_slot_ssid().await.unwrap_or_default();
        if !ssid.trim().is_empty() {
            return true;
        }
    }
    false
}

async fn compute_provisioning_state(
    device: &ScoutDevice,
    tested_wifi_slots_ok: &HashSet<u8>,
) -> ProvisioningState {
    let config_status = device
        .get_config_status()
        .await
        .unwrap_or(ConfigStatus::Ready);

    match config_status {
        ConfigStatus::Rejected => return ProvisioningState::Rejected,
        ConfigStatus::Revoked => return ProvisioningState::Revoked,
        ConfigStatus::ClockSkew => return ProvisioningState::ClockSkew,
        ConfigStatus::ReplayDetected => return ProvisioningState::ReplayDetected,
        ConfigStatus::NeedsEnrollment => return ProvisioningState::NeedsEnrollment,
        _ => {}
    }

    let wifi_configured = has_any_wifi_configured(device).await;

    // We treat "tested" as either:
    // - successful test run during this tool session, OR
    // - firmware already latched FullyProvisioned (which implies WiFi + /hello succeeded)
    let wifi_tested_ok =
        !tested_wifi_slots_ok.is_empty() || config_status == ConfigStatus::FullyProvisioned;

    // "Fully Provisioned" definition (strict):
    // - ConfigStatus::FullyProvisioned (set by firmware after /hello succeeds)
    // - Enrollment info contains provisioned=true
    // - At least one WiFi network is configured
    // - At least one configured WiFi has been tested (or /hello implies it)
    let enrollment_info = device.get_enrollment_info().await.unwrap_or_default();
    let enrollment_provisioned = enrollment_info_says_provisioned(&enrollment_info);

    if config_status == ConfigStatus::FullyProvisioned
        && enrollment_provisioned
        && wifi_configured
        && wifi_tested_ok
    {
        return ProvisioningState::FullyProvisioned;
    }

    if !wifi_configured {
        return ProvisioningState::NeedsConfiguration;
    }

    if !wifi_tested_ok {
        return ProvisioningState::NeedsWifiTest;
    }

    if !enrollment_provisioned {
        return ProvisioningState::NeedsEnrollment;
    }

    ProvisioningState::PartiallyProvisioned
}

/// Run the main CLI workflow
pub async fn run() -> Result<()> {
    println!("\n🧊 {}\n", t!("welcome_title"));
    println!("{}", t!("welcome_desc"));
    println!("{}\n", t!("device_mode_hint"));

    // Step 1: Discover and connect to device
    let device = ScoutDevice::discover_and_connect().await?;
    info!("{}", t!("connected"));

    // Step 2: Authenticate with PIN
    let auth_result = authenticate_with_device(&device).await;
    if let Err(e) = auth_result {
        error!("Authentication failed: {}", e);
        device.disconnect().await?;
        return Err(e);
    }

    // Step 3: Post-auth menu
    let result = post_auth_menu(&device).await;

    // Always disconnect cleanly
    device.disconnect().await?;

    result
}

/// After PIN auth, show a simple menu of user actions.
async fn post_auth_menu(device: &ScoutDevice) -> Result<()> {
    let mut tested_wifi_slots_ok: HashSet<u8> = HashSet::new();

    loop {
        println!("\n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        println!("✅ Authenticated");
        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n");

        // Helpful provisioning status (matches operator expectations).
        let provisioning = compute_provisioning_state(device, &tested_wifi_slots_ok).await;
        match provisioning {
            ProvisioningState::FullyProvisioned => {
                println!("✅ Status: Fully Provisioned\n");
                println!("    - WiFi tested and working");
                println!("    - Enrollment provisioned=true");
                println!("    - /hello verified (no 401)\n");
            }
            ProvisioningState::PartiallyProvisioned => {
                println!("🧪 Status: Provisioned, but not fully verified yet\n");
                println!("    - WiFi is tested");
                println!("    - Enrollment looks provisioned");
                println!("    - Waiting for /hello verification\n");
            }
            ProvisioningState::NeedsEnrollment => {
                println!("🔒 Status: Needs Enrollment (admin approval required)\n");
            }
            ProvisioningState::NeedsConfiguration => {
                println!("⚠️  Status: Needs Configuration\n");
                println!("    - No WiFi networks saved on the device\n");
                println!(
                    "    Fix: Choose 'Change WiFi Settings' to add a network, then test it.\n"
                );
            }
            ProvisioningState::NeedsWifiTest => {
                println!("🧪 Status: Needs WiFi Test\n");
                println!(
                    "    - WiFi networks are saved, but none have been tested in this session\n"
                );
                println!("    Fix: Choose 'Test WiFi Connection' to verify one network.\n");
            }
            ProvisioningState::ClockSkew => {
                println!("🕐 Status: Clock skew detected (may block /hello)\n");
            }
            ProvisioningState::ReplayDetected => {
                println!("🔁 Status: Replay detected (retry may succeed)\n");
            }
            ProvisioningState::Rejected => {
                println!("⛔ Status: Device is rejected by the server\n");
            }
            ProvisioningState::Revoked => {
                println!("⛔ Status: Device is revoked by the server\n");
            }
        }

        let quiet_label = if device.supports_quiet_mode() {
            let enabled = device.get_quiet_mode_enabled().await.unwrap_or(false);
            format!("Quiet Mode: {}", if enabled { "ON" } else { "OFF" })
        } else {
            "Quiet Mode (not supported by firmware)".to_string()
        };

        let mut choices = vec![
            "View WiFi Settings".to_string(),
            "Test WiFi Connection".to_string(),
            "View Enrollment Certificate (Admin needed)".to_string(),
            "Change WiFi Settings".to_string(),
            "Change Enrollment (Admin needed)".to_string(),
            quiet_label.clone(),
            "Wipe Device Data (Factory Reset)".to_string(),
        ];

        if provisioning == ProvisioningState::FullyProvisioned {
            choices.push("Save and Exit (Reboot)".to_string());
        }

        choices.push("Reboot Device".to_string());
        choices.push("Exit".to_string());

        let main_menu_page_size = choices.len();
        let choice = Select::new("What would you like to do?", choices)
            .with_page_size(main_menu_page_size)
            .prompt()?;

        match choice.as_str() {
            "View WiFi Settings" => {
                view_configuration(device).await?;
            }

            "Test WiFi Connection" => {
                test_wifi_connection(device, &mut tested_wifi_slots_ok).await?;
            }

            "View Enrollment Certificate (Admin needed)" => {
                let info = device.get_enrollment_info().await?;
                let info = info.trim();

                println!("\n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                println!("🔐 ENROLLMENT INFO (Admin)");
                println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n");

                if info.is_empty() {
                    println!("(no enrollment info reported)\n");
                } else {
                    println!("{}\n", info);
                }
            }

            "Change WiFi Settings" => {
                // Keep the existing UX: require mobile hotspot verification before allowing Save.
                let mut verified_count = 0;
                match ensure_mobile_slot_verified(device).await {
                    Ok(true) => {
                        verified_count += 1;
                        tested_wifi_slots_ok.insert(0);
                    }
                    Ok(false) => {}
                    Err(e) => return Err(e),
                }
                match configuration_menu(device, &mut verified_count, &mut tested_wifi_slots_ok)
                    .await?
                {
                    WifiSettingsOutcome::SavedAndExit => {
                        // Device will reboot; exiting the tool is the least confusing.
                        return Ok(());
                    }
                    WifiSettingsOutcome::BackToMainMenu => {
                        continue;
                    }
                }
            }

            "Change Enrollment (Admin needed)" => {
                if Confirm::new(
                    "This will reset enrollment on the device (wipe server keys) and require re-approval. Continue?",
                )
                .with_default(false)
                .prompt()?
                {
                    device.request_enrollment_reset().await?;
                    println!("\nEnrollment reset requested.\n");

                    // After reset, guide straight into the enrollment flow.
                    if check_enrollment(device).await? {
                        // Enrollment succeeded; firmware will reboot after the tool releases it.
                        return Ok(());
                    }
                }
            }

            s if s == quiet_label => {
                if !device.supports_quiet_mode() {
                    println!(
                        "\nThis device firmware does not support Quiet Mode over BLE yet.\n\
Update the device firmware and rebuild the tool, then try again.\n"
                    );
                    continue;
                }

                let selected = Select::new(
                    "Set Quiet Mode:",
                    vec![
                        "Enable".to_string(),
                        "Disable".to_string(),
                        "Cancel".to_string(),
                    ],
                )
                .with_page_size(10)
                .prompt()?;

                match selected.as_str() {
                    "Enable" => {
                        device.set_quiet_mode_enabled(true).await?;
                        println!("\nQuiet Mode enabled.\n");
                    }
                    "Disable" => {
                        device.set_quiet_mode_enabled(false).await?;
                        println!("\nQuiet Mode disabled.\n");
                    }
                    _ => {}
                }
            }

            "Wipe Device Data (Factory Reset)" => {
                if !device.supports_wipe_settings() {
                    println!(
                        "\nThis device firmware does not support wiping settings over BLE yet.\n\
Update the device firmware and rebuild the tool, then try again.\n"
                    );
                    continue;
                }

                if Confirm::new(
                    "This will wipe WiFi networks and settings stored on the device and then reboot. Continue?",
                )
                .with_default(false)
                .prompt()?
                {
                    println!("\nRequesting device wipe... (device will reboot)");
                    device.request_wipe_settings().await?;
                    println!(
                        "Wipe requested. No status will be returned because the device reboots.\n\
What gets wiped: saved WiFi networks, quiet mode, deep sleep settings, cached time, alert state, and config status.\n\
What is preserved: device identity / keys in the secure namespace (so the server still recognizes the device).\n\
After reboot, re-run the tool to confirm networks are empty.\n"
                    );
                    return Ok(());
                }
            }

            "Reboot Device" => {
                println!("\nRequesting device reboot...");
                match device.request_reboot().await {
                    Ok(()) => {
                        println!("Reboot requested. The BLE connection may drop immediately.\n");
                        return Ok(());
                    }
                    Err(e) => {
                        println!("Could not reboot device: {}\n", e);
                    }
                }
            }

            "Save and Exit (Reboot)" => {
                println!(
                    "\nDevice is Fully Provisioned. Selecting this will reboot the device.\n\
Unless WiFi settings change, you should not need to use wifi-setup.exe again.\n"
                );

                if Confirm::new("Reboot now and exit?")
                    .with_default(true)
                    .prompt()?
                {
                    println!("Requesting device reboot...");
                    let _ = device.request_reboot().await;
                    return Ok(());
                }
            }

            "Exit" => return Ok(()),

            _ => {}
        }
    }
}

/// Prompt for PIN and authenticate
async fn authenticate_with_device(device: &ScoutDevice) -> Result<()> {
    println!("📱 Look at your Scout device screen for a 4-digit PIN.\n");

    // Track attempts based on actual device responses (WrongPin/Locked), not loop iterations.
    // This avoids showing "0 attempts remaining" early on platforms where the firmware
    // doesn't return the remaining-attempts byte.
    let mut failed_attempts: u8 = 0;
    loop {
        if failed_attempts >= 3 {
            return Err(anyhow!("Too many failed PIN attempts"));
        }

        // Run blocking input in a separate thread to avoid blocking the async runtime.
        let label = t!("enter_pin");
        let help = t!("pin_help");
        let pin = tokio::task::spawn_blocking(move || {
            Text::new(&label).with_help_message(&help).prompt()
        })
        .await??;

        let pin = pin.trim().to_string();
        if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            println!("⚠️  {}\n", t!("pin_error"));
            continue;
        }

        match device.authenticate(&pin).await {
            Ok(AuthStatus::Authenticated) => {
                println!("✅ Authenticated successfully!\n");
                return Ok(());
            }
            Ok(AuthStatus::WrongPin { remaining_attempts }) => {
                failed_attempts = failed_attempts.saturating_add(1);

                // Some firmware versions only return a 1-byte auth status (no remaining count).
                // If remaining_attempts is missing/0, compute from our failed_attempts counter.
                let computed_remaining = 3u8.saturating_sub(failed_attempts);
                let remaining_attempts = if remaining_attempts == 0 {
                    computed_remaining
                } else {
                    remaining_attempts
                };

                println!("❌ Wrong PIN. {} attempts remaining.\n", remaining_attempts);
            }
            Ok(AuthStatus::Locked) => {
                return Err(anyhow!(
                    "Device locked due to too many failed attempts. Please restart the device."
                ));
            }
            Ok(AuthStatus::Unauthenticated) => {
                // Treat as transient; don't decrement attempts.
                println!("⚠️  Authentication failed, please try again.\n");
            }
            Err(e) => {
                if e.to_string().contains("The object has been closed") {
                    return Err(anyhow!(
                        "Connection lost. The device may have timed out. Please try again."
                    ));
                }
                return Err(e);
            }
        }
    }
}

/// Check if device needs enrollment. Returns true if enrollment happened and we should exit.
async fn check_enrollment(device: &ScoutDevice) -> Result<bool> {
    let status = device.get_config_status().await?;

    match status {
        ConfigStatus::NeedsEnrollment => {
            println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
            println!("🔒 DEVICE ENROLLMENT REQUIRED");
            println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n");
            println!(
                "This device is connected to WiFi but not yet enrolled in your organization.\n"
            );

            let url = device.get_enrollment_url().await?;
            println!("1. Open this URL in your browser to approve the device:");
            println!("   {}\n", url);

            println!("2. After approving, paste the Confirmation Token below:\n");

            loop {
                // Use a hidden prompt so the token isn't echoed into the terminal scrollback.
                // This also avoids messy console output on Windows when long strings wrap.
                let raw = tokio::task::spawn_blocking(move || {
                    Password::new("Confirmation Token:")
                        .without_confirmation()
                        .prompt()
                })
                .await??;

                // Be resilient to copy/paste that includes whitespace/newlines.
                let token: String = raw.chars().filter(|c| !c.is_whitespace()).collect();

                if token.is_empty() {
                    continue;
                }

                // Let the user sanity-check what will be sent without dumping the whole token
                // into the terminal scrollback.
                let preview_len = 12usize;
                let head: String = token.chars().take(preview_len).collect();
                let tail: String = token
                    .chars()
                    .rev()
                    .take(preview_len)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                println!(
                    "\nToken received (len {}): {}…{}\n",
                    token.len(),
                    head,
                    tail
                );

                if !Confirm::new("Send this token to the device?")
                    .with_default(true)
                    .prompt()?
                {
                    continue;
                }

                if let Err(e) = device.confirm_enrollment(&token).await {
                    println!("\n❌ Failed to send token over Bluetooth: {}", e);
                    continue;
                }

                match device.poll_enrollment_result().await? {
                    EnrollmentResult::Success => {
                        // Wait until the device reports it is fully provisioned (firmware sets this
                        // only after /hello succeeds without 401).
                        let start = std::time::Instant::now();
                        let timeout = std::time::Duration::from_secs(20);
                        loop {
                            let st = device
                                .get_config_status()
                                .await
                                .unwrap_or(ConfigStatus::Ready);
                            if st == ConfigStatus::FullyProvisioned {
                                break;
                            }

                            if start.elapsed() > timeout {
                                return Err(anyhow!(
                                    "Enrollment succeeded but /hello verification did not complete. Please check WiFi/time and try again."
                                ));
                            }

                            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        }

                        device.enrollment_reboot_ok().await?;
                        println!("\n✅ Enrollment successful and device is fully provisioned. Rebooting...");
                        return Ok(true);
                    }
                    EnrollmentResult::Fail => {
                        println!("\n❌ Enrollment confirmation failed. Please check the token and try again.");
                        continue;
                    }
                    EnrollmentResult::Pending => {
                        // Should not happen after poll
                        continue;
                    }
                }
            }
        }
        ConfigStatus::Rejected => Err(anyhow!("Device is Rejected by the server.")),
        ConfigStatus::Revoked => Err(anyhow!("Device certificate is Revoked.")),
        _ => Ok(false),
    }
}

/// Ensure slot 0 (Mobile) is verified. Returns Ok(true) if a test was run and passed.
async fn ensure_mobile_slot_verified(device: &ScoutDevice) -> Result<bool> {
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!("📱 MOBILE HOTSPOT SETUP (Required)");
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n");

    // Select Slot 0
    device.set_active_slot(0).await?;
    let status = device.get_active_slot_status().await?;
    let ssid = device.get_active_slot_ssid().await?;

    if status == SlotStatus::Verified || status == SlotStatus::Active {
        println!("✅ Mobile hotspot \"{}\" is already verified.\n", ssid);
        if Confirm::new("Do you want to use this existing configuration?")
            .with_default(true)
            .prompt()?
        {
            return Ok(false); // No new test run
        }
    } else {
        println!("⚠️  The mobile hotspot is your emergency backup.");
        println!("    We need to verify it works before continuing.\n");
    }

    loop {
        println!("1. Enable hotspot on your phone");
        println!("2. Enter the hotspot details below:\n");

        // Ask for SSID/Pass
        let ssid_input = Text::new("Hotspot SSID:").with_default(&ssid).prompt()?;

        // Pass is write-only, cannot read back. Always prompt empty.
        let pass_input = Password::new("Hotspot Password:")
            .without_confirmation()
            .prompt()?;

        device.write_active_slot_ssid(&ssid_input).await?;
        device.write_active_slot_password(&pass_input).await?;

        println!("\n⏳ Testing connection to \"{}\"...", ssid_input);

        let test_res = device.test_active_slot().await?;

        if print_test_result(&test_res) {
            println!("✅ Mobile hotspot verified!\n");
            return Ok(true); // Test passed
        }

        println!("\n[R] Retry  [E] Edit credentials  [Q] Quit");
        let choice = Select::new("Selection:", vec!["Retry", "Edit credentials", "Quit"])
            .with_page_size(10)
            .prompt()?;

        if choice == "Quit" {
            return Err(anyhow!("User aborted mobile setup"));
        }
        if choice == "Edit credentials" {
            continue; // Loop back
        }

        if choice == "Retry" {
            println!("\n⏳ Retrying connection to \"{}\"...", ssid_input);
            let retry_res = device.test_active_slot().await?;
            if print_test_result(&retry_res) {
                println!("✅ Mobile hotspot verified!\n");
                return Ok(true);
            }
            // If failed again, loop back to menu
        }
    }
}

/// Print test result and return true if success
fn print_test_result(res: &TestResult) -> bool {
    // Some firmware versions only return a raw success/fail code (no JSON details).
    // In that case, avoid printing fake-looking metrics like "0ms" and "unknown".
    let is_detail_placeholder =
        res.rssi == 0 && res.latency == 0 && res.http_status == 0 && res.ip.trim() == "unknown";

    match res.status {
        TestStatusCode::Success => {
            if is_detail_placeholder {
                println!("   ✓ Connection test succeeded");
                return true;
            }
            println!("   ✓ WiFi connected ({} dBm)", res.rssi);
            println!("   ✓ Got IP: {}", res.ip);
            println!("   ✓ Backend reachable ({}ms)", res.latency);
            println!("   ✓ HTTP 200 OK from icebreaker.nyc");
            true
        }
        TestStatusCode::WiFiFailed => {
            if is_detail_placeholder {
                println!("   ✗ Connection test failed");
                return false;
            }
            println!("   ✗ WiFi connection failed");
            println!("     (Check password or range)");
            false
        }
        TestStatusCode::NoIP => {
            println!("   ✓ WiFi connected ({} dBm)", res.rssi);
            println!("   ✗ Failed to get IP address (DHCP failed)");
            false
        }
        TestStatusCode::DNSFailed => {
            println!("   ✓ WiFi connected ({} dBm)", res.rssi);
            println!("   ✓ Got IP: {}", res.ip);
            println!("   ✗ DNS resolution failed for icebreaker.nyc");
            false
        }
        TestStatusCode::HttpError => {
            println!("   ✓ WiFi connected ({} dBm)", res.rssi);
            println!("   ✓ Got IP: {}", res.ip);
            println!(
                "   ✗ HTTP Error: {} (Backend reachable but returned error)",
                res.http_status
            );
            false
        }
        _ => {
            println!("   ✗ Test failed (Code: {:?})", res.status);
            false
        }
    }
}

// Helper struct to cache slot info
#[derive(Clone)]
struct SlotInfo {
    ssid: String,
    status: SlotStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WifiSettingsOutcome {
    BackToMainMenu,
    SavedAndExit,
}

/// Main configuration menu loop (Slots 1-4)
async fn configuration_menu(
    device: &ScoutDevice,
    verified_count: &mut i32,
    tested_wifi_slots_ok: &mut HashSet<u8>,
) -> Result<WifiSettingsOutcome> {
    // Initial fetch of status (this might take a few seconds but provides a better UX)
    println!("⏳ Loading current configuration...");
    let mut slots: Vec<SlotInfo> = Vec::new();
    // 0 is Mobile, 1-4 are others. We only edit 1-4 here.
    // But we might as well fetch all 1-4.
    for i in 1..=4 {
        device.set_active_slot(i).await?;
        let ssid = device.get_active_slot_ssid().await?;
        let status = device.get_active_slot_status().await?;
        slots.push(SlotInfo { ssid, status });
    }

    loop {
        println!("\n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        println!("📶 ADDITIONAL NETWORKS (Optional)");
        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");

        let mut choices = Vec::new();

        choices.push("📋 List all networks details".to_string());

        // Helper to format option
        let format_option = |name: &str, info: &SlotInfo| -> String {
            let status_icon = match info.status {
                SlotStatus::Verified | SlotStatus::Active => "✓",
                SlotStatus::Configured => "?",
                SlotStatus::Empty => " ",
            };

            let ssid_display = if info.ssid.is_empty() {
                "(empty)".to_string()
            } else {
                info.ssid.clone()
            };

            format!(
                "{} Configure {} [{}] ({})",
                if info.status == SlotStatus::Empty {
                    "➕"
                } else {
                    "⚙️ "
                },
                name,
                ssid_display,
                status_icon
            )
        };

        // Helper to format clear option
        let format_clear_option = |name: &str, info: &SlotInfo| -> String {
            if info.status == SlotStatus::Empty {
                return String::new(); // Don't show clear for empty slots
            }
            format!("🗑️  Forget {} [{}]", name, info.ssid)
        };

        choices.push(format_option("Home Network (Slot 1)", &slots[0]));
        choices.push(format_option("Work Network (Slot 2)", &slots[1]));
        choices.push(format_option("Network 3 (Slot 3)", &slots[2]));
        choices.push(format_option("Network 4 (Slot 4)", &slots[3]));

        // Add "Forget/Clear" options for configured slots
        for (i, slot) in slots.iter().enumerate() {
            let label = match i {
                0 => "Home Network (Slot 1)",
                1 => "Work Network (Slot 2)",
                2 => "Network 3 (Slot 3)",
                3 => "Network 4 (Slot 4)",
                _ => continue,
            };
            let opt = format_clear_option(label, slot);
            if !opt.is_empty() {
                choices.push(opt);
            }
        }

        if *verified_count > 0 {
            choices.push("💾 Save and Exit".to_string());
        } else {
            choices.push("💾 Save and Exit (⚠️ Test a network first)".to_string());
        }

        choices.push("⬅️ Back to Main Menu".to_string());

        let wifi_menu_page_size = choices.len();
        let selection = Select::new("What would you like to do?", choices.clone())
            .with_page_size(wifi_menu_page_size)
            .prompt()?;

        if selection.starts_with("📋") {
            view_configuration(device).await?;
        } else if selection.contains("Configure") && selection.contains("(Slot 1)") {
            if configure_slot(device, 1, "Home Network").await? {
                *verified_count += 1;
                tested_wifi_slots_ok.insert(1);
            }
            update_slot_cache(device, 1, &mut slots[0]).await?;
        } else if selection.contains("Configure") && selection.contains("(Slot 2)") {
            if configure_slot(device, 2, "Work Network").await? {
                *verified_count += 1;
                tested_wifi_slots_ok.insert(2);
            }
            update_slot_cache(device, 2, &mut slots[1]).await?;
        } else if selection.contains("Configure") && selection.contains("(Slot 3)") {
            if configure_slot(device, 3, "Network 3").await? {
                *verified_count += 1;
                tested_wifi_slots_ok.insert(3);
            }
            update_slot_cache(device, 3, &mut slots[2]).await?;
        } else if selection.contains("Configure") && selection.contains("(Slot 4)") {
            if configure_slot(device, 4, "Network 4").await? {
                *verified_count += 1;
                tested_wifi_slots_ok.insert(4);
            }
            update_slot_cache(device, 4, &mut slots[3]).await?;
        } else if selection.contains("Forget") {
            // Handle forget logic
            if selection.contains("(Slot 1)") {
                clear_slot(device, 1, "Home Network", &mut slots[0]).await?;
            } else if selection.contains("(Slot 2)") {
                clear_slot(device, 2, "Work Network", &mut slots[1]).await?;
            } else if selection.contains("(Slot 3)") {
                clear_slot(device, 3, "Network 3", &mut slots[2]).await?;
            } else if selection.contains("(Slot 4)") {
                clear_slot(device, 4, "Network 4", &mut slots[3]).await?;
            }
        } else if selection.starts_with("💾") {
            if *verified_count > 0 {
                device.save_and_apply().await?;
                println!("✅ Configuration saved! Device will reboot.\n");
                return Ok(WifiSettingsOutcome::SavedAndExit);
            } else {
                println!("\n⚠️  You must successfully verify at least one network connection before saving.");
                println!("   Please configure a network and choose 'Yes' when asked to test it.\n");
            }
        } else if selection.starts_with("⬅️") {
            return Ok(WifiSettingsOutcome::BackToMainMenu);
        }
    }

    // Unreachable (loop always returns on Back/Save), but keep a safe fallback.
    #[allow(unreachable_code)]
    Ok(WifiSettingsOutcome::BackToMainMenu)
}

async fn test_wifi_connection(
    device: &ScoutDevice,
    tested_wifi_slots_ok: &mut HashSet<u8>,
) -> Result<()> {
    println!("\n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!("🧪 TEST WIFI CONNECTION");
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n");

    // List slots that have a saved SSID.
    let mut slot_choices: Vec<(u8, String)> = Vec::new();
    for i in 0u8..=4u8 {
        // Selecting the slot primes the SSID/pass buffers from NVS.
        if device.set_active_slot(i).await.is_err() {
            continue;
        }
        let ssid = device.get_active_slot_ssid().await.unwrap_or_default();
        let ssid = ssid.trim().to_string();
        if ssid.is_empty() {
            continue;
        }

        let label = match i {
            0 => "Mobile (Slot 0)",
            1 => "Home (Slot 1)",
            2 => "Work (Slot 2)",
            3 => "Network 3 (Slot 3)",
            _ => "Network 4 (Slot 4)",
        };

        slot_choices.push((i, format!("{}: {}", label, ssid)));
    }

    if slot_choices.is_empty() {
        println!("No saved WiFi networks found on the device.\n");
        println!("Use 'Change WiFi Settings' to add a network first.\n");
        return Ok(());
    }

    let mut labels: Vec<String> = slot_choices.iter().map(|(_, s)| s.clone()).collect();
    labels.push("Cancel".to_string());

    let page_size = labels.len();
    let selected = Select::new("Select a network to test:", labels)
        .with_page_size(page_size)
        .prompt()?;

    if selected == "Cancel" {
        return Ok(());
    }

    let (slot_idx, _) = slot_choices
        .into_iter()
        .find(|(_, s)| *s == selected)
        .ok_or_else(|| anyhow!("Selection not found"))?;

    device.set_active_slot(slot_idx).await?;
    let ssid = device.get_active_slot_ssid().await.unwrap_or_default();
    println!("\n⏳ Testing saved WiFi network: \"{}\"...", ssid.trim());

    let res = device.test_active_slot().await?;
    if print_test_result(&res) {
        tested_wifi_slots_ok.insert(slot_idx);
        println!("\n✅ WiFi test succeeded.\n");
    } else {
        println!("\n❌ WiFi test failed.\n");
        println!("Tip: Use 'Change WiFi Settings' to update credentials and test again.\n");
    }

    Ok(())
}

async fn update_slot_cache(device: &ScoutDevice, i: u8, slot: &mut SlotInfo) -> Result<()> {
    device.set_active_slot(i).await?;
    slot.ssid = device.get_active_slot_ssid().await?;
    slot.status = device.get_active_slot_status().await?;
    Ok(())
}

async fn clear_slot(device: &ScoutDevice, i: u8, name: &str, slot: &mut SlotInfo) -> Result<()> {
    if Confirm::new(&format!("Are you sure you want to forget {}?", name))
        .with_default(false)
        .prompt()?
    {
        device.set_active_slot(i).await?;
        device.clear_active_slot().await?;
        println!("✅ {} cleared.", name);
        // Refresh cache
        update_slot_cache(device, i, slot).await?;
    }
    Ok(())
}

async fn view_configuration(device: &ScoutDevice) -> Result<()> {
    // Fetch first, then print table, so output stays tidy.
    let pb = indicatif::ProgressBar::new_spinner();
    pb.set_style(
        indicatif::ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .unwrap(),
    );
    pb.set_message("Reading WiFi settings...");
    pb.enable_steady_tick(std::time::Duration::from_millis(100));

    let mut rows: Vec<(String, String, SlotStatus)> = Vec::new();
    for i in 0..5 {
        device.set_active_slot(i).await?;
        let ssid = device.get_active_slot_ssid().await?;
        let status = device.get_active_slot_status().await?;

        let label = match i {
            0 => "Mobile",
            1 => "Home",
            2 => "Work",
            _ => "Other",
        };

        rows.push((format!("{}.{}", i, label), ssid, status));
    }

    pb.finish_and_clear();

    println!("\n📶 Current WiFi Configuration:\n");
    println!("┌────────────┬────────────────────────────────┬──────────────┐");
    println!("│ Slot       │ SSID                           │ Status       │");
    println!("├────────────┼────────────────────────────────┼──────────────┤");

    for (slot_label, ssid, status) in rows {
        let status_str = match status {
            SlotStatus::Empty => "(empty)",
            SlotStatus::Configured => "Configured",
            SlotStatus::Verified => "Verified ✓",
            SlotStatus::Active => "Active",
        };

        let display_ssid = if status == SlotStatus::Empty {
            "(empty)".to_string()
        } else {
            ssid
        };

        println!(
            "│ {:<10} │ {:<30} │ {:<12} │",
            slot_label,
            truncate_str(&display_ssid, 30),
            status_str
        );
    }

    println!("└────────────┴────────────────────────────────┴──────────────┘\n");
    Ok(())
}

async fn configure_slot(device: &ScoutDevice, slot_idx: u8, name: &str) -> Result<bool> {
    device.set_active_slot(slot_idx).await?;
    let existing_ssid = device.get_active_slot_ssid().await?;
    let status = device.get_active_slot_status().await?;

    println!("\n⚙️  Configuring {} (Slot {})", name, slot_idx);
    if status != SlotStatus::Empty {
        println!("   Current SSID: {}", existing_ssid);
        if !Confirm::new("Overwrite?").with_default(false).prompt()? {
            return Ok(false);
        }
    }

    // Check if clear needed? No, overwrite covers it.

    let ssid = Text::new("Network Name (SSID):").prompt()?;
    let password = Password::new("Password:").without_confirmation().prompt()?;

    device.write_active_slot_ssid(&ssid).await?;
    device.write_active_slot_password(&password).await?;

    println!("✅ Settings updated.");

    if Confirm::new("Test this connection now?")
        .with_default(true)
        .prompt()?
    {
        println!("\n⏳ Testing connection to \"{}\"...", ssid);
        let res = device.test_active_slot().await?;
        if print_test_result(&res) {
            return Ok(true);
        }
    }

    Ok(false)
}

/// Truncate a string to max length with ellipsis
fn truncate_str(s: &str, max_len: usize) -> String {
    let len_chars = s.chars().count();
    if len_chars <= max_len {
        return s.to_string();
    }
    if max_len <= 3 {
        return "...".chars().take(max_len).collect();
    }

    let mut out: String = s.chars().take(max_len - 3).collect();
    out.push_str("...");
    out
}
