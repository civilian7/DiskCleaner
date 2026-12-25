//! 드라이브의 부가 정보 — 볼륨 이름 · 파일 시스템 · 디스크 모델 · 종류 · 상태.
//!
//! Windows 는 저장소 관리 정보(Get-Volume · Get-PhysicalDisk)를 PowerShell 로 한 번 읽는다. 몇 초 걸려서
//! 별도 스레드에서 돈다. 온도 · 수명 같은 값은 관리자 권한이 있어야 나와서 읽지 않는다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Info {
    /// 볼륨 이름
    pub label: String,
    /// 파일 시스템(NTFS 등)
    pub fs: String,
    /// 디스크 모델. 네트워크 드라이브면 공유 경로.
    pub model: String,
    /// SSD · HDD 와 연결 방식(NVMe · SATA · USB), 또는 「네트워크」
    pub kind: String,
    /// 볼륨 상태와 디스크 상태 가운데 나쁜 쪽 — Healthy · Warning · Unhealthy. 모르면 빈 값.
    pub health: String,
}

/// 드라이브 루트(`C:\`) → 정보. 다 읽으면 Some 이 된다.
pub type Shared = Arc<Mutex<Option<HashMap<String, Info>>>>;

pub fn start() -> Shared {
    let shared: Shared = Arc::new(Mutex::new(None));
    let sh = shared.clone();
    std::thread::spawn(move || {
        let map = read();
        *sh.lock().unwrap() = Some(map);
    });
    shared
}

#[cfg(windows)]
const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$disks = Get-PhysicalDisk
Get-Volume | Where-Object DriveLetter | ForEach-Object {
  $v = $_
  $part = Get-Partition -DriveLetter $v.DriveLetter | Select-Object -First 1
  $pd = if ($part) { $disks | Where-Object DeviceId -eq $part.DiskNumber | Select-Object -First 1 }
  "{0}`t{1}`t{2}`t{3}`t{4}`t{5}`t{6}`t{7}" -f $v.DriveLetter, $v.FileSystemLabel, $v.FileSystemType, $v.HealthStatus, $pd.FriendlyName, $pd.MediaType, $pd.BusType, $pd.HealthStatus
}
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=4' | ForEach-Object {
  "{0}`t{1}`t{2}`t`t{3}`tNET`t`t" -f $_.DeviceID.Substring(0,1), $_.VolumeName, $_.FileSystem, $_.ProviderName
}
"#;

#[cfg(windows)]
fn read() -> HashMap<String, Info> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut map = HashMap::new();
    let Ok(out) = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return map;
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f.len() < 8 || f[0].len() != 1 {
            continue;
        }
        let (vol_health, media, bus, disk_health) = (f[3], f[5], f[6], f[7]);
        let kind = if media == "NET" {
            "네트워크".to_string()
        } else {
            // 「Unspecified」(USB 메모리 등)는 종류를 모르는 것이라 뺀다.
            [media, bus].iter().filter(|s| !s.is_empty() && **s != "Unspecified").copied().collect::<Vec<_>>().join(" · ")
        };
        map.insert(
            format!("{}:\\", f[0].to_ascii_uppercase()),
            Info {
                label: f[1].to_string(),
                fs: f[2].to_string(),
                model: f[4].to_string(),
                kind,
                health: worse(vol_health, disk_health).to_string(),
            },
        );
    }
    map
}

/// 두 상태 가운데 나쁜 쪽.
#[cfg(windows)]
fn worse<'a>(a: &'a str, b: &'a str) -> &'a str {
    let rank = |s: &str| match s {
        "Unhealthy" => 3,
        "Warning" => 2,
        "Healthy" => 1,
        _ => 0,
    };
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

#[cfg(not(windows))]
fn read() -> HashMap<String, Info> {
    HashMap::new()
}
