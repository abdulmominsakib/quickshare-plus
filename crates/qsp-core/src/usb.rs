use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;

use crate::error::{QspError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbDeviceInfo {
    pub serial: String,
    pub model: String,
    pub state: String, // "device" | "unauthorized" | "offline" | "mtp_only"
    pub transport: String, // "adb" | "mtp_hardware"
    pub android_version: Option<String>,
    pub battery_level: Option<u8>,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbScanResult {
    pub adb_available: bool,
    pub adb_path: Option<String>,
    pub devices: Vec<UsbDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbTransferResult {
    pub files_transferred: usize,
    pub total_bytes: u64,
    pub duration_ms: u64,
    pub average_bps: u64,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
const ANDROID_VENDORS: &[&str] = &[
    "18d1", // Google
    "04e8", // Samsung
    "2717", // Xiaomi
    "2a70", // OnePlus
    "22d9", // Oppo / Realme
    "22b8", // Motorola
    "12d1", // Huawei
    "0fce", // Sony
    "0b05", // Asus
    "3537", // Nothing
    "1004", // LG
    "0bb4", // HTC
    "2ae5", // Fairphone
];

fn new_hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let cmd = Command::new(program);
    #[cfg(windows)]
    let cmd = {
        let mut cmd = cmd;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        cmd
    };
    cmd
}

pub fn find_adb_binary() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ADB_PATH") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    #[cfg(windows)]
    {
        for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Some(root) = std::env::var_os(var) {
                let pb = PathBuf::from(root).join("platform-tools").join("adb.exe");
                if pb.is_file() {
                    return Some(pb);
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let pb = PathBuf::from(local)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb.exe");
            if pb.is_file() {
                return Some(pb);
            }
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let prof = PathBuf::from(profile);
            for rel in [
                r"AppData\Local\Android\Sdk\platform-tools\adb.exe",
                r"scoop\shims\adb.exe",
            ] {
                let pb = prof.join(rel);
                if pb.is_file() {
                    return Some(pb);
                }
            }
        }
        for candidate in [
            r"C:\ProgramData\chocolatey\bin\adb.exe",
            r"C:\platform-tools\adb.exe",
        ] {
            let pb = PathBuf::from(candidate);
            if pb.is_file() {
                return Some(pb);
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let sdk_adb = PathBuf::from(home).join("Library/Android/sdk/platform-tools/adb");
            if sdk_adb.is_file() {
                return Some(sdk_adb);
            }
        }
        for candidate in [
            "/opt/homebrew/bin/adb",
            "/usr/local/bin/adb",
            "/usr/bin/adb",
        ] {
            let pb = PathBuf::from(candidate);
            if pb.is_file() {
                return Some(pb);
            }
        }
    }
    let bin_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let pb = dir.join(bin_name);
            if pb.is_file() {
                return Some(pb);
            }
        }
    }
    None
}

const ADB_TIMEOUT: Duration = Duration::from_secs(8);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PULL_PUSH_TIMEOUT: Duration = Duration::from_secs(60 * 30);

/// Run a command with a hard timeout; the child is killed if it is dropped on timeout.
async fn output_timeout(cmd: &mut Command, dur: Duration) -> std::io::Result<std::process::Output> {
    cmd.kill_on_drop(true);
    match tokio::time::timeout(dur, cmd.output()).await {
        Ok(r) => r,
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "adb command timed out",
        )),
    }
}

pub async fn scan_usb_devices() -> UsbScanResult {
    let adb = find_adb_binary();
    let adb_path = adb.as_ref().map(|p| p.display().to_string());
    let mut devices = Vec::new();

    if let Some(adb_bin) = adb {
        if let Ok(out) = output_timeout(
            new_hidden_command(&adb_bin)
            .args(["devices", "-l"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
            ADB_TIMEOUT,
        ).await
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines().skip(1) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let parts: Vec<&str> = trimmed.split_whitespace().collect();
                    if parts.len() < 2 {
                        continue;
                    }
                    let serial = parts[0].to_string();
                    let state = parts[1].to_string();
                    let mut model = serial.clone();
                    for tok in &parts[2..] {
                        if let Some(m) = tok.strip_prefix("model:") {
                            model = m.replace('_', " ");
                        }
                    }

                    let mut info = UsbDeviceInfo {
                        serial: serial.clone(),
                        model,
                        state: state.clone(),
                        transport: "adb".into(),
                        android_version: None,
                        battery_level: None,
                        total_bytes: None,
                        free_bytes: None,
                    };

                    if state == "device" {
                        info.android_version =
                            adb_shell_trim(&adb_bin, &serial, "getprop ro.build.version.release")
                                .await;
                        if let Some(bat) =
                            adb_shell_trim(&adb_bin, &serial, "dumpsys battery | grep level")
                                .await
                        {
                            info.battery_level = bat
                                .split(':')
                                .nth(1)
                                .and_then(|v| v.trim().parse::<u8>().ok());
                        }
                        if let Some(df) = adb_shell_trim(&adb_bin, &serial, "df -k /sdcard").await {
                            for df_line in df.lines().skip(1) {
                                let cols: Vec<&str> = df_line.split_whitespace().collect();
                                if cols.len() >= 4 {
                                    if let (Ok(total_kb), Ok(avail_kb)) =
                                        (cols[1].parse::<u64>(), cols[3].parse::<u64>())
                                    {
                                        info.total_bytes = Some(total_kb * 1024);
                                        info.free_bytes = Some(avail_kb * 1024);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    devices.push(info);
                }
            }
        }
    }

    // Also probe macOS USB hardware tree so MTP-only phones appear with helpful guidance
    #[cfg(target_os = "macos")]
    {
        let mtp_devices = probe_macos_android_usb().await;
        for mtp in mtp_devices {
            // Skip phones already listed over ADB (same serial or model).
            let dup = devices
                .iter()
                .any(|d| d.serial == mtp.serial || (d.transport == "adb" && d.model == mtp.model));
            if !dup {
                devices.push(mtp);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mtp_devices = probe_windows_android_usb().await;
        for mtp in mtp_devices {
            let dup = devices
                .iter()
                .any(|d| d.serial == mtp.serial || (d.transport == "adb" && d.model == mtp.model));
            if !dup {
                devices.push(mtp);
            }
        }
    }

    UsbScanResult {
        adb_available: adb_path.is_some(),
        adb_path,
        devices,
    }
}

#[cfg(target_os = "windows")]
async fn probe_windows_android_usb() -> Vec<UsbDeviceInfo> {
    let vid_pattern = ANDROID_VENDORS
        .iter()
        .map(|v| v.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join("|");
    let script = format!(
        "Get-PnpDevice -PresentOnly -Class USB,WPD -ErrorAction SilentlyContinue | Where-Object {{ $_.InstanceId -match 'VID_({vid_pattern})' }} | Select-Object FriendlyName,InstanceId | ConvertTo-Json -Compress"
    );
    let Ok(out) = output_timeout(
        new_hidden_command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
        PROBE_TIMEOUT,
    )
    .await
    else {
        return Vec::new();
    };
    if !out.status.success() || out.stdout.is_empty() {
        return Vec::new();
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return Vec::new();
    };
    let items: Vec<&serde_json::Value> = match &json {
        serde_json::Value::Array(arr) => arr.iter().collect(),
        serde_json::Value::Object(_) => vec![&json],
        _ => Vec::new(),
    };
    items
        .into_iter()
        .map(|item| {
            let model = item
                .get("FriendlyName")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Android USB Device")
                .to_string();
            let serial = item
                .get("InstanceId")
                .and_then(|v| v.as_str())
                .and_then(|id| id.rsplit('\\').next())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("usb-mtp")
                .to_string();
            UsbDeviceInfo {
                serial,
                model,
                state: "mtp_only".into(),
                transport: "mtp_hardware".into(),
                android_version: None,
                battery_level: None,
                total_bytes: None,
                free_bytes: None,
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
async fn probe_macos_android_usb() -> Vec<UsbDeviceInfo> {
    let Ok(out) = output_timeout(
        new_hidden_command("system_profiler")
        .args(["SPUSBDataType", "-json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null()),
        PROBE_TIMEOUT,
    ).await
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    collect_usb_items(&json, &mut found);
    found
}

#[cfg(target_os = "macos")]
fn collect_usb_items(val: &serde_json::Value, out: &mut Vec<UsbDeviceInfo>) {
    match val {
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_usb_items(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(vid) = map.get("vendor_id").and_then(|v| v.as_str()) {
                let vid_lower = vid.to_ascii_lowercase();
                if ANDROID_VENDORS
                    .iter()
                    .any(|av| vid_lower.starts_with(&format!("0x{av}")))
                {
                    let name = map
                        .get("_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Android USB Device")
                        .to_string();
                    let serial = map
                        .get("serial_num")
                        .and_then(|v| v.as_str())
                        .unwrap_or("usb-mtp")
                        .to_string();
                    out.push(UsbDeviceInfo {
                        serial,
                        model: name,
                        state: "mtp_only".into(),
                        transport: "mtp_hardware".into(),
                        android_version: None,
                        battery_level: None,
                        total_bytes: None,
                        free_bytes: None,
                    });
                }
            }
            for (_, v) in map {
                collect_usb_items(v, out);
            }
        }
        _ => {}
    }
}

async fn adb_shell_trim(adb: &Path, serial: &str, cmd: &str) -> Option<String> {
    let out = output_timeout(
        new_hidden_command(adb)
        .args(["-s", serial, "shell", cmd])
        .stdout(Stdio::piped())
        .stderr(Stdio::null()),
        ADB_TIMEOUT,
    ).await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn require_adb() -> Result<PathBuf> {
    find_adb_binary().ok_or_else(|| {
        #[cfg(target_os = "windows")]
        {
            QspError::Usb(
                "ADB binary not found. Run `winget install Google.PlatformTools` or set ADB_PATH."
                    .into(),
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            QspError::Usb(
                "ADB binary not found. Install android-platform-tools or set ADB_PATH.".into(),
            )
        }
    })
}

fn shell_escape(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

pub async fn usb_list_dir(serial: &str, path: &str) -> Result<Vec<UsbEntry>> {
    let adb = require_adb()?;
    let clean_path = if path.trim().is_empty() {
        "/sdcard"
    } else {
        path.trim()
    };
    // Trailing slash so symlinked roots like /sdcard list their contents, not the link itself.
    let list_path = if clean_path.ends_with('/') {
        clean_path.to_string()
    } else {
        format!("{clean_path}/")
    };
    let cmd = format!("ls -la {}", shell_escape(&list_path));
    let out = output_timeout(
        new_hidden_command(adb)
        .args(["-s", serial, "shell", &cmd])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped()),
        ADB_TIMEOUT,
    ).await?;
    if !out.status.success() {
        return Err(QspError::Usb(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("total ") {
            continue;
        }
        if let Some(entry) = parse_ls_line(clean_path, trimmed) {
            entries.push(entry);
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

fn parse_ls_line(parent: &str, line: &str) -> Option<UsbEntry> {
    // Toybox / Android `ls -la` format:
    // drwxrwx--x 4 root sdcard_rw 4096 2026-12-01 10:15 Download
    // -rw-rw---- 1 u0_a123 media_rw 123456 2026-12-01 10:15 photo.jpg
    let mut parts = line.splitn(8, char::is_whitespace);
    let perms = parts.next()?;
    let is_dir = perms.starts_with('d') || perms.starts_with('l');
    if !perms.starts_with('-') && !is_dir {
        return None;
    }
    // Skip links/owner/group by splitting carefully while preserving filename whitespace
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 8 {
        return None;
    }
    // Find date token YYYY-MM-DD
    let date_idx = tokens.iter().position(|t| {
        t.len() == 10 && t.as_bytes().get(4) == Some(&b'-') && t.as_bytes().get(7) == Some(&b'-')
    })?;
    if date_idx + 2 >= tokens.len() {
        return None;
    }
    let size: u64 = tokens[date_idx - 1].parse().unwrap_or(0);
    let modified = format!("{} {}", tokens[date_idx], tokens[date_idx + 1]);
    let time_tok = tokens[date_idx + 1];
    let time_byte_pos = line.find(time_tok)?;
    let raw_name = line[time_byte_pos + time_tok.len()..].trim();
    let name = if perms.starts_with('l') {
        raw_name.split(" -> ").next().unwrap_or(raw_name).to_string()
    } else {
        raw_name.to_string()
    };
    if name == "." || name == ".." || name.is_empty() {
        return None;
    }
    let full_path = if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), name)
    };
    Some(UsbEntry {
        name,
        path: full_path,
        is_dir,
        size,
        modified,
    })
}

pub async fn usb_pull_files(
    serial: &str,
    remote_paths: Vec<String>,
    local_dir: &Path,
) -> Result<UsbTransferResult> {
    let adb = require_adb()?;
    std::fs::create_dir_all(local_dir)?;
    let start = Instant::now();
    let mut total_bytes = 0u64;
    let mut count = 0usize;

    for rp in remote_paths {
        let base = rp
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("item");
        let dest = local_dir.join(base);
        let out = output_timeout(
            new_hidden_command(&adb)
            .args(["-s", serial, "pull", &rp, &dest.display().to_string()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
            PULL_PUSH_TIMEOUT,
        ).await?;
        if !out.status.success() {
            return Err(QspError::Usb(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        if let Ok(m) = std::fs::metadata(&dest) {
            total_bytes += m.len();
        }
        count += 1;
    }

    let elapsed_ms = start.elapsed().as_millis().max(1) as u64;
    let avg_bps = (total_bytes as u128 * 1000 / elapsed_ms as u128) as u64;
    Ok(UsbTransferResult {
        files_transferred: count,
        total_bytes,
        duration_ms: elapsed_ms,
        average_bps: avg_bps,
    })
}

pub async fn usb_push_files(
    serial: &str,
    local_paths: Vec<PathBuf>,
    remote_dir: &str,
) -> Result<UsbTransferResult> {
    let adb = require_adb()?;
    let start = Instant::now();
    let mut total_bytes = 0u64;
    let mut count = 0usize;
    let target_dir = if remote_dir.trim().is_empty() {
        "/sdcard/Download"
    } else {
        remote_dir.trim()
    };

    for lp in local_paths {
        if let Ok(m) = std::fs::metadata(&lp) {
            total_bytes += m.len();
        }
        let out = output_timeout(
            new_hidden_command(&adb)
            .args(["-s", serial, "push", &lp.display().to_string(), target_dir])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
            PULL_PUSH_TIMEOUT,
        ).await?;
        if !out.status.success() {
            return Err(QspError::Usb(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        count += 1;
    }

    let elapsed_ms = start.elapsed().as_millis().max(1) as u64;
    let avg_bps = (total_bytes as u128 * 1000 / elapsed_ms as u128) as u64;
    Ok(UsbTransferResult {
        files_transferred: count,
        total_bytes,
        duration_ms: elapsed_ms,
        average_bps: avg_bps,
    })
}

pub async fn usb_mkdir(serial: &str, path: &str) -> Result<()> {
    let adb = require_adb()?;
    let cmd = format!("mkdir -p {}", shell_escape(path));
    let out = output_timeout(
        new_hidden_command(adb)
        .args(["-s", serial, "shell", &cmd]),
        ADB_TIMEOUT,
    ).await?;
    if !out.status.success() {
        return Err(QspError::Usb(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

pub async fn usb_delete(serial: &str, paths: Vec<String>) -> Result<()> {
    let adb = require_adb()?;
    for p in paths {
        let cmd = format!("rm -rf {}", shell_escape(&p));
        let out = output_timeout(
            new_hidden_command(&adb)
            .args(["-s", serial, "shell", &cmd]),
            ADB_TIMEOUT,
        ).await?;
        if !out.status.success() {
            return Err(QspError::Usb(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
    }
    Ok(())
}
