use glob::glob;
use log::info;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AcpiGuidMapping {
    pub guid: String,
    pub name: String,
    pub description: String,
    pub detected: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AcpiMethodMapping {
    pub name: String,
    pub purpose: String,
    pub hardware_feature: String,
    pub detected: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AcpiReport {
    pub dsdt_found: bool,
    pub ssdt_count: usize,
    pub iasl_available: bool,
    pub acpidump_available: bool,
    pub guids: Vec<AcpiGuidMapping>,
    pub methods: Vec<AcpiMethodMapping>,
    pub markdown_summary: String,
}

pub struct AcpiDiagnosticRunner;

pub(crate) const REPORTS_DIR: &str = "/var/lib/omen-space-daemon/reports";
const MAX_TRIAGE_ARCHIVES: usize = 5;

static REPORT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Restrict a dynamic identifier (such as a DMI board ID) to safe filename characters.
pub(crate) fn sanitize_filename_segment(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Write a world-readable (0644) report file atomically inside a caller-chosen
/// directory without following symlinks on the temp file or target.
pub(crate) fn write_report_atomic(
    dir: &Path,
    filename: &str,
    contents: &str,
) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    if filename.is_empty()
        || filename == "."
        || filename == ".."
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains('\0')
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid report filename",
        ));
    }

    if !dir.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o755);
        builder.create(dir)?;
    }

    let seq = REPORT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_path = dir.join(format!(".{filename}.{}.{seq}.tmp", std::process::id()));
    let final_path = dir.join(filename);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp_path)?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp_path, &final_path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res.map(|()| final_path)
}

impl AcpiDiagnosticRunner {
    pub fn analyze_acpi_tables() -> AcpiReport {
        info!("Extracting and analyzing ACPI DSDT/SSDT tables for HP WMI & EC symbols...");

        let dsdt_path = Path::new("/sys/firmware/acpi/tables/DSDT");
        let dsdt_found = dsdt_path.exists();

        let ssdt_entries: Vec<PathBuf> = glob("/sys/firmware/acpi/tables/SSDT*")
            .ok()
            .map(|g| g.filter_map(Result::ok).collect())
            .unwrap_or_default();
        let ssdt_count = ssdt_entries.len();

        let iasl_available = Command::new("iasl").arg("-v").output().is_ok();
        let acpidump_available = Command::new("acpidump").arg("-h").output().is_ok();

        // Target HP WMI GUIDs
        let mut guids = vec![
            AcpiGuidMapping {
                guid: "5FB70034-AE3E-411C-8E97-10B9B93B54D0".to_string(),
                name: "HP WMI Thermal & Power Profile GUID".to_string(),
                description:
                    "Controls Performance Modes (Quiet, Balanced, Performance/OMEN) and Fan Curves"
                        .to_string(),
                detected: false,
            },
            AcpiGuidMapping {
                guid: "95F24279-4D7B-4334-9387-AC7F57838F64".to_string(),
                name: "HP WMI MUX Switch GUID".to_string(),
                description: "Controls GPU Switching (Hybrid, Discrete, Integrated graphics mode)"
                    .to_string(),
                detected: false,
            },
            AcpiGuidMapping {
                guid: "08D86410-C7D0-474F-94F0-A0E18A49C4C4".to_string(),
                name: "HP WMI System Telemetry & Event GUID".to_string(),
                description: "Handles OMEN physical hotkeys, keybindings, and sensor notifications"
                    .to_string(),
                detected: false,
            },
            AcpiGuidMapping {
                guid: "2D141180-1034-43B0-A23A-31AE4484B429".to_string(),
                name: "HP OMEN Lighting Control GUID".to_string(),
                description: "Handles 4-zone and per-key keyboard RGB backlight control"
                    .to_string(),
                detected: false,
            },
        ];

        // Target ACPI WMI & EC Methods
        let mut methods = vec![
            AcpiMethodMapping {
                name: "WMAA".to_string(),
                purpose: "HP WMI Command Method A".to_string(),
                hardware_feature: "Thermal Policies, Performance Profile Switching & Power Limits"
                    .to_string(),
                detected: false,
            },
            AcpiMethodMapping {
                name: "WMBB".to_string(),
                purpose: "HP WMI Command Method B".to_string(),
                hardware_feature: "Keyboard RGB Lighting & Zone Colors".to_string(),
                detected: false,
            },
            AcpiMethodMapping {
                name: "WMCB".to_string(),
                purpose: "HP WMI Command Method C".to_string(),
                hardware_feature: "Direct Fan Speed Queries & Diagnostic Sensor Readouts"
                    .to_string(),
                detected: false,
            },
            AcpiMethodMapping {
                name: "HWMC".to_string(),
                purpose: "HP WMI Master Controller".to_string(),
                hardware_feature: "BIOS ACPI WMI dispatcher".to_string(),
                detected: false,
            },
            AcpiMethodMapping {
                name: "HPCC".to_string(),
                purpose: "HP Command Center ACPI Node".to_string(),
                hardware_feature: "OMEN Gaming Hub hardware handoff".to_string(),
                detected: false,
            },
        ];

        // Collect all ACPI table paths to scan individually without heavy buffer allocation
        let mut table_paths = Vec::new();
        if dsdt_found {
            table_paths.push(dsdt_path.to_path_buf());
        }
        table_paths.extend(ssdt_entries.iter().cloned());

        for table_path in &table_paths {
            if let Ok(bytes) = fs::read(table_path) {
                for g in &mut guids {
                    if !g.detected {
                        let guid_bytes = g.guid.as_bytes();
                        let clean_guid_bytes = g.guid.replace('-', "").into_bytes();
                        if bytes
                            .windows(guid_bytes.len())
                            .any(|w| w.eq_ignore_ascii_case(guid_bytes))
                            || bytes
                                .windows(clean_guid_bytes.len())
                                .any(|w| w.eq_ignore_ascii_case(&clean_guid_bytes))
                        {
                            g.detected = true;
                        }
                    }
                }

                for m in &mut methods {
                    if !m.detected {
                        let m_bytes = m.name.as_bytes();
                        if bytes.windows(m_bytes.len()).any(|w| w == m_bytes) {
                            m.detected = true;
                        }
                    }
                }
            }
        }

        // Check HID Per-Key RGB device availability across HP, Darfon, Primax, SteelSeries, and HID LampArray (#364)
        let mut hid_device_info =
            "No HP/ODM HID Per-Key RGB Controller detected on /dev/hidraw*".to_string();
        if let Ok(entries) = glob("/sys/class/hidraw/hidraw*") {
            let mut found_nodes = Vec::new();
            for entry in entries.filter_map(Result::ok) {
                let uevent_path = entry.join("device/uevent");
                let dev_name = entry
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                let uevent = fs::read_to_string(&uevent_path).unwrap_or_default();
                let desc = fs::read(entry.join("device/report_descriptor")).unwrap_or_default();
                let is_lamparray = desc.starts_with(&[0x05, 0x59, 0x09, 0x01]);
                let is_known_vid = uevent.contains("03F0")
                    || uevent.contains("0D62")
                    || uevent.contains("0461")
                    || uevent.contains("1038");
                if is_known_vid || is_lamparray {
                    let hid_id = uevent
                        .lines()
                        .find(|l| l.starts_with("HID_ID="))
                        .unwrap_or("");
                    let hid_name = uevent
                        .lines()
                        .find(|l| l.starts_with("HID_NAME="))
                        .unwrap_or("");
                    found_nodes.push(format!(
                        "/dev/{} ({} {}{})",
                        dev_name,
                        hid_id.trim_start_matches("HID_ID="),
                        hid_name.trim_start_matches("HID_NAME="),
                        if is_lamparray { ", LampArray" } else { "" }
                    ));
                }
            }
            if !found_nodes.is_empty() {
                hid_device_info = format!("Active: {}", found_nodes.join("; "));
            }
        }

        // Generate Markdown analysis table
        let mut md_lines = vec![
            "# ACPI DSDT & SSDT Symbol Analysis Report".to_string(),
            format!(
                "- **DSDT Table Present:** {}",
                if dsdt_found {
                    "Yes (/sys/firmware/acpi/tables/DSDT)"
                } else {
                    "No"
                }
            ),
            format!("- **SSDT Tables Found:** {}", ssdt_count),
            format!("- **HID Per-Key RGB Controller:** {}", hid_device_info),
            format!(
                "- **ACPICA `iasl` Available:** {}",
                if iasl_available {
                    "Yes"
                } else {
                    "No (Install acpica-tools for full disassembly)"
                }
            ),
            format!(
                "- **ACPICA `acpidump` Available:** {}",
                if acpidump_available { "Yes" } else { "No" }
            ),
            String::new(),
            "## Discovered HP WMI GUIDs & ACPI Methods".to_string(),
            "| ACPI Symbol / GUID | Name & Purpose | Hardware Feature Mapped | Detection Status |"
                .to_string(),
            "| --- | --- | --- | --- |".to_string(),
        ];

        for g in &guids {
            md_lines.push(format!(
                "| `{}` | {} | {} | {} |",
                g.guid,
                g.name,
                g.description,
                if g.detected {
                    "Confirmed Active"
                } else {
                    "Not Present"
                }
            ));
        }

        for m in &methods {
            md_lines.push(format!(
                "| Method `{}` | {} | {} | {} |",
                m.name,
                m.purpose,
                m.hardware_feature,
                if m.detected {
                    "Confirmed Active"
                } else {
                    "Not Present"
                }
            ));
        }

        let markdown_summary = md_lines.join("\n");

        AcpiReport {
            dsdt_found,
            ssdt_count,
            iasl_available,
            acpidump_available,
            guids,
            methods,
            markdown_summary,
        }
    }

    pub fn generate_triage_bundle() -> String {
        Self::generate_triage_bundle_in(Path::new(REPORTS_DIR))
    }

    fn generate_triage_bundle_in(reports_root: &Path) -> String {
        use std::os::unix::fs::DirBuilderExt;

        let timestamp = chrono_like_timestamp();
        let seq = REPORT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let bundle_name = format!("omen-triage-{}-{}-{}", timestamp, std::process::id(), seq);
        let bundle_dir = reports_root.join(&bundle_name);
        let archive_path = reports_root.join(format!(
            "omen-space-triage-{}-{}-{}.tar.gz",
            timestamp,
            std::process::id(),
            seq
        ));

        if !reports_root.exists() {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o755);
            if let Err(e) = builder.create(reports_root) {
                log::warn!(
                    "Failed to create reports directory {}: {}",
                    reports_root.display(),
                    e
                );
                return String::new();
            }
        }
        let mut bundle_builder = fs::DirBuilder::new();
        bundle_builder.mode(0o755);
        if let Err(e) = bundle_builder.create(&bundle_dir) {
            log::warn!(
                "Failed to create triage directory {}: {}",
                bundle_dir.display(),
                e
            );
            return String::new();
        }

        // 1. Run ACPI analysis
        let acpi_report = Self::analyze_acpi_tables();
        let _ = write_report_atomic(
            &bundle_dir,
            "acpi-dsdt-ssdt-mapping.md",
            &acpi_report.markdown_summary,
        );

        // 2. Run WMI 1000-point diagnostics
        let wmi_report = crate::wmi_diagnostics::WmiDiagnosticRunner::run_full_suite();
        if let Ok(json) = serde_json::to_string_pretty(&wmi_report) {
            let _ = write_report_atomic(&bundle_dir, "wmi-1000-diagnostics.json", &json);
        }

        // 3. System info
        let board_id = read_dmi_field("board_name");
        let product_name = read_dmi_field("product_name");
        let bios_ver = read_dmi_field("bios_version");
        let sys_info = serde_json::json!({
            "board_id": board_id,
            "product_name": product_name,
            "bios_version": bios_ver,
            "kernel": read_file_line("/proc/sys/kernel/osrelease"),
            "os_release": read_file_line("/etc/os-release"),
        });
        let _ = write_report_atomic(
            &bundle_dir,
            "system-info.json",
            &serde_json::to_string_pretty(&sys_info).unwrap_or_default(),
        );

        // 4. Extract journal / dmesg for hp-wmi & omen
        let dmesg_output = Command::new("sh")
            .arg("-c")
            .arg("dmesg | grep -Ei 'hp-wmi|omen|acpi|wmi' | tail -n 250")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_else(|_| "Failed to collect dmesg".to_string());
        let _ = write_report_atomic(&bundle_dir, "journal-hp-wmi.log", &dmesg_output);

        // 5. Generate GitHub Issue Markdown Template
        let issue_template = format!(
            "# OMENSpace Triage Report - {} ({})\n\n\
            ## System Details\n\
            - **Product Name:** {}\n\
            - **Board ID:** {}\n\
            - **BIOS Version:** {}\n\
            - **Kernel:** {}\n\n\
            ## Diagnostics Status\n\
            - **WMI & EC Score:** {}\n\
            - **ACPI DSDT Found:** {}\n\
            - **SSDT Tables:** {}\n\n\
            ## ACPI Symbol Mapping\n\
            ```markdown\n\
            {}\n\
            ```\n\n\
            *Generated automatically by OMENSpace Daemon on {}*",
            product_name,
            board_id,
            product_name,
            board_id,
            bios_ver,
            read_file_line("/proc/sys/kernel/osrelease"),
            wmi_report.status_summary,
            if acpi_report.dsdt_found { "Yes" } else { "No" },
            acpi_report.ssdt_count,
            acpi_report.markdown_summary,
            timestamp
        );
        let _ = write_report_atomic(&bundle_dir, "github-issue-template.md", &issue_template);

        // 6. Compress into .tar.gz inside the root-owned reports directory
        let tar_ok = Command::new("tar")
            .args([
                "-czf",
                &archive_path.to_string_lossy(),
                "-C",
                &reports_root.to_string_lossy(),
                &bundle_name,
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        if tar_ok && archive_path.exists() {
            if let Err(e) = fs::remove_dir_all(&bundle_dir) {
                log::warn!(
                    "Failed to remove staging triage directory {}: {}",
                    bundle_dir.display(),
                    e
                );
            }
            prune_old_triage_archives(reports_root, MAX_TRIAGE_ARCHIVES);
            let path_str = archive_path.to_string_lossy().into_owned();
            info!("Successfully generated triage bundle at {}", path_str);
            path_str
        } else {
            let _ = fs::remove_file(&archive_path);
            bundle_dir.to_string_lossy().into_owned()
        }
    }
}

fn triage_archive_sort_key(name: &str) -> Option<(u64, u64, u64)> {
    let stem = name
        .strip_prefix("omen-space-triage-")?
        .strip_suffix(".tar.gz")?;
    let mut parts = stem.split('-');
    let ts = parts.next()?.parse::<u64>().ok()?;
    let pid = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let seq = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    Some((ts, pid, seq))
}

fn prune_old_triage_archives(reports_root: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(reports_root) else {
        return;
    };
    let mut archives = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let Some(key) = triage_archive_sort_key(&name) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        archives.push((mtime, key, name, path));
    }
    archives.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    for (_, _, _, old_path) in archives.into_iter().skip(keep) {
        if let Err(e) = fs::remove_file(&old_path) {
            log::warn!(
                "Failed to prune old triage archive {}: {}",
                old_path.display(),
                e
            );
        }
    }
}

fn read_dmi_field(entry: &str) -> String {
    let path = format!("/sys/class/dmi/id/{}", entry);
    fs::read_to_string(path)
        .unwrap_or_else(|_| "Unknown".to_string())
        .trim()
        .to_string()
}

fn read_file_line(path: &str) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|_| "Unknown".to_string())
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

fn chrono_like_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{}", secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn sanitize_filename_segment_strips_path_chars() {
        assert_eq!(sanitize_filename_segment("8BD4\n"), "8BD4");
        assert_eq!(sanitize_filename_segment("../../etc/passwd"), "etcpasswd");
        assert_eq!(sanitize_filename_segment("  /// "), "unknown");
        assert_eq!(sanitize_filename_segment("8A17_v2-rev"), "8A17_v2-rev");
    }

    #[test]
    fn write_report_atomic_replaces_symlink_without_following_target() {
        let base =
            std::env::temp_dir().join(format!("omen-report-atomic-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let victim = base.join("victim.txt");
        fs::write(&victim, "original").unwrap();

        let reports_dir = base.join("reports");
        fs::create_dir_all(&reports_dir).unwrap();
        let link = reports_dir.join("report.json");
        std::os::unix::fs::symlink(&victim, &link).unwrap();

        let out = write_report_atomic(&reports_dir, "report.json", "{\"ok\":true}").unwrap();
        assert_eq!(out, link);
        assert_eq!(fs::read_to_string(&victim).unwrap(), "original");
        assert_eq!(fs::read_to_string(&out).unwrap(), "{\"ok\":true}");
        assert!(!fs::symlink_metadata(&out).unwrap().file_type().is_symlink());
        assert_eq!(
            fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert!(write_report_atomic(&reports_dir, "../escape", "x").is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn prune_old_triage_archives_keeps_newest_and_ignores_other_files() {
        let base =
            std::env::temp_dir().join(format!("omen-triage-prune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let keep_other = base.join("wmi-diagnostics-report.json");
        fs::write(&keep_other, "{}").unwrap();
        let keep_dir = base.join("omen-space-triage-999-1-1.tar.gz");
        fs::create_dir_all(&keep_dir).unwrap();

        for i in 1..=7u64 {
            let p = base.join(format!("omen-space-triage-{}-1-{i}.tar.gz", 1000 + i));
            fs::write(&p, format!("archive-{i}")).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        prune_old_triage_archives(&base, MAX_TRIAGE_ARCHIVES);

        assert!(keep_other.exists());
        assert!(keep_dir.is_dir());
        for i in 1..=2u64 {
            let p = base.join(format!("omen-space-triage-{}-1-{i}.tar.gz", 1000 + i));
            assert!(!p.exists(), "expected {} to be pruned", p.display());
        }
        for i in 3..=7u64 {
            let p = base.join(format!("omen-space-triage-{}-1-{i}.tar.gz", 1000 + i));
            assert!(p.exists(), "expected {} to be kept", p.display());
        }

        let _ = fs::remove_dir_all(&base);
    }
}
