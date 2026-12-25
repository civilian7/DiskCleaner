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
    /// 디스크 온도(°C)와 디스크가 알려 주는 경고 온도. 읽지 못하면 None.
    pub temp: Option<(i16, Option<i16>)>,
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
  "{0}`t{1}`t{2}`t{3}`t{4}`t{5}`t{6}`t{7}`t{8}" -f $v.DriveLetter, $v.FileSystemLabel, $v.FileSystemType, $v.HealthStatus, $pd.FriendlyName, $pd.MediaType, $pd.BusType, $pd.HealthStatus, $part.DiskNumber
}
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=4' | ForEach-Object {
  "{0}`t{1}`t{2}`t`t{3}`tNET`t`t`t" -f $_.DeviceID.Substring(0,1), $_.VolumeName, $_.FileSystem, $_.ProviderName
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
                temp: f.get(8).and_then(|n| n.parse::<u32>().ok()).and_then(temperature),
            },
        );
    }
    map
}

/// 디스크 온도(°C)와 경고 온도 — 디스크에 온도 속성을 묻는다. 관리자 권한이 필요 없다(접근 권한 0 으로 연다).
/// 온도를 알려 주지 않는 디스크(USB 메모리 등)는 None.
#[cfg(windows)]
fn temperature(disk: u32) -> Option<(i16, Option<i16>)> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut u8, disp: u32, flags: u32, tmpl: isize) -> isize;
        fn DeviceIoControl(h: isize, code: u32, inp: *const u8, in_len: u32, out: *mut u8, out_len: u32, ret: *mut u32, ov: *mut u8) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const STORAGE_DEVICE_TEMPERATURE_PROPERTY: u32 = 52;
    let name: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\PhysicalDrive{disk}")).encode_wide().chain(Some(0)).collect();
    // 읽기 · 쓰기 권한 없이 연다 — 속성만 묻는다.
    let h = unsafe { CreateFileW(name.as_ptr(), 0, 3, std::ptr::null_mut(), 3, 0, 0) };
    if h == -1 || h == 0 {
        return None;
    }
    let mut query = [0u8; 12];
    query[..4].copy_from_slice(&STORAGE_DEVICE_TEMPERATURE_PROPERTY.to_le_bytes());
    let mut out = [0u8; 512];
    let mut got = 0u32;
    let ok = unsafe { DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, query.as_ptr(), 12, out.as_mut_ptr(), 512, &mut got, std::ptr::null_mut()) };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return None;
    }
    parse_temperature(&out[..(got as usize).min(512)])
}

/// `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` — 머리 24바이트(경고 온도는 10번째 바이트부터, 개수는 12번째부터) 뒤에 16바이트짜리 온도 정보가 이어진다.
/// 여러 감지기 가운데 첫 번째(디스크 전체 온도)를 쓴다. 말이 안 되는 값은 버린다.
#[cfg(any(windows, test))]
fn parse_temperature(out: &[u8]) -> Option<(i16, Option<i16>)> {
    let short = |at: usize| out.get(at..at + 2).map(|b| i16::from_le_bytes([b[0], b[1]]));
    if short(12)? < 1 {
        return None;
    }
    let temp = short(24 + 2)?;
    let warn = short(10).filter(|w| (30..=120).contains(w));
    (1..=120).contains(&temp).then_some((temp, warn))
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

/// plist(XML)에서 `key` 의 값 — 글 · 수는 그대로, 참 · 거짓은 `true` · `false`.
#[cfg(any(target_os = "macos", test))]
fn plist_value(xml: &str, key: &str) -> Option<String> {
    let rest = &xml[xml.find(&format!("<key>{key}</key>"))? + key.len() + 11..];
    let rest = rest.trim_start();
    if rest.starts_with("<true/>") {
        return Some("true".into());
    }
    if rest.starts_with("<false/>") {
        return Some("false".into());
    }
    let tag = ["string", "integer", "real"].into_iter().find(|t| rest.starts_with(&format!("<{t}>")))?;
    let body = &rest[tag.len() + 2..];
    let text = &body[..body.find(&format!("</{tag}>"))?];
    Some(text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'"))
}

/// `disk3s3s1` · `disk0s2` → `disk3` · `disk0`.
#[cfg(any(target_os = "macos", test))]
fn whole_disk(id: &str) -> String {
    let digits = id.strip_prefix("disk").map(|r| r.chars().take_while(|c| c.is_ascii_digit()).count()).unwrap_or(0);
    if digits == 0 {
        return id.to_string();
    }
    id[..4 + digits].to_string()
}

/// 볼륨의 plist 와 그 볼륨이 얹힌 실제 디스크의 plist 로 정보를 만든다.
#[cfg(any(target_os = "macos", test))]
fn mac_info(volume: &str, disk: &str) -> Info {
    let pick = |key: &str| plist_value(disk, key).filter(|v| !v.is_empty()).or_else(|| plist_value(volume, key).filter(|v| !v.is_empty()));
    let media = match pick("SolidState").as_deref() {
        Some("true") => "SSD",
        Some("false") => "HDD",
        _ => "",
    };
    // 연결 방식 — 애플 실리콘 내장 디스크는 「Apple Fabric」, NVMe 는 「PCI-Express」로 나온다.
    let bus = match pick("BusProtocol").as_deref() {
        Some("Apple Fabric") => crate::i18n::t("내장").to_string(),
        Some("PCI-Express") | Some("PCI") => "NVMe".to_string(),
        Some("Disk Image") => crate::i18n::t("디스크 이미지").to_string(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    let health = match pick("SMARTStatus").as_deref() {
        Some("Verified") => "Healthy",
        Some("Failing") => "Unhealthy",
        _ => "",
    };
    Info {
        label: plist_value(volume, "VolumeName").unwrap_or_default(),
        fs: plist_value(volume, "FilesystemName").unwrap_or_default(),
        model: plist_value(disk, "MediaName").unwrap_or_default().trim().to_string(),
        kind: [media, bus.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · "),
        health: health.to_string(),
        // macOS 는 SMART 도구 없이 온도를 알려 주지 않는다.
        temp: None,
    }
}

/// macOS — `diskutil info` 로 읽는다. 볼륨마다 한 번, 그 볼륨이 얹힌 디스크마다 한 번.
#[cfg(target_os = "macos")]
fn read() -> HashMap<String, Info> {
    let info = |what: &str| {
        let out = std::process::Command::new("diskutil").args(["info", "-plist", what]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let mut roots = vec!["/".to_string()];
    if let Ok(rd) = std::fs::read_dir("/Volumes") {
        roots.extend(rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path().display().to_string()));
    }
    let mut disks: HashMap<String, String> = HashMap::new();
    let mut map = HashMap::new();
    for root in roots {
        // 네트워크 볼륨은 디스크가 아니라 여기서 빠진다.
        let Some(volume) = info(&root) else { continue };
        // APFS 볼륨은 컨테이너(합성 디스크) 위에 있다 — 실제 디스크는 「물리 저장소」 쪽이다.
        let on = plist_value(&volume, "APFSPhysicalStore").or_else(|| plist_value(&volume, "ParentWholeDisk")).map(|id| whole_disk(&id));
        let disk = match on {
            Some(id) => disks.entry(id.clone()).or_insert_with(|| info(&id).unwrap_or_default()).clone(),
            None => String::new(),
        };
        map.insert(root, mac_info(&volume, &disk));
    }
    map
}

#[cfg(not(any(windows, target_os = "macos")))]
fn read() -> HashMap<String, Info> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_temperature() {
        // SATA SSD: 경고 70, 감지기 1개, 36도.
        let mut out = vec![0u8; 40];
        out[8..10].copy_from_slice(&i16::MIN.to_le_bytes());
        out[10..12].copy_from_slice(&70i16.to_le_bytes());
        out[12..14].copy_from_slice(&1u16.to_le_bytes());
        out[26..28].copy_from_slice(&36i16.to_le_bytes());
        assert_eq!(parse_temperature(&out), Some((36, Some(70))));
        // 감지기가 없거나, 값이 잘렸거나, 말이 안 되면 없다.
        out[12] = 0;
        assert_eq!(parse_temperature(&out), None);
        out[12] = 1;
        assert_eq!(parse_temperature(&out[..26]), None);
        out[26..28].copy_from_slice(&0i16.to_le_bytes());
        assert_eq!(parse_temperature(&out), None);
    }

    #[test]
    fn reads_a_mac_volume() {
        let volume = "<dict>\n<key>VolumeName</key>\n<string>Macintosh HD</string>\n<key>FilesystemName</key>\n<string>APFS</string>\n<key>MediaName</key>\n<string></string>\n\
            <key>SolidState</key>\n<true/>\n<key>BusProtocol</key>\n<string>Apple Fabric</string>\n<key>ParentWholeDisk</key>\n<string>disk3</string>\n\
            <key>APFSPhysicalStores</key>\n<array><dict><key>APFSPhysicalStore</key>\n<string>disk0s2</string></dict></array>\n</dict>";
        let disk = "<dict>\n<key>MediaName</key>\n<string>APPLE SSD AP0512Q</string>\n<key>SMARTStatus</key>\n<string>Verified</string>\n<key>SolidState</key>\n<true/>\n</dict>";
        assert_eq!(plist_value(volume, "APFSPhysicalStore").as_deref(), Some("disk0s2"));
        assert_eq!((whole_disk("disk0s2"), whole_disk("disk3s3s1"), whole_disk("disk12")), ("disk0".into(), "disk3".into(), "disk12".into()));
        let i = mac_info(volume, disk);
        assert_eq!((i.label.as_str(), i.fs.as_str(), i.model.as_str(), i.kind.as_str(), i.health.as_str()), ("Macintosh HD", "APFS", "APPLE SSD AP0512Q", "SSD · 내장", "Healthy"));
        // 디스크 정보를 못 읽어도 볼륨에서 아는 만큼은 채운다.
        let usb = "<dict><key>VolumeName</key><string>HDD</string><key>FilesystemName</key><string>APFS</string><key>BusProtocol</key><string>USB</string></dict>";
        let i = mac_info(usb, "");
        assert_eq!((i.kind.as_str(), i.health.as_str(), i.model.as_str()), ("USB", "", ""));
    }
}
