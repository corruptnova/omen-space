//! Software hotkey actions for the OMEN key, Calculator key, and P1-P6 macro keys.
//!
//! Persisted in `~/.config/omenspace/settings.json` under the
//! `hotkey_actions` object. `calc` defaults to [`HotkeyAction::Default`] so
//! desktop environments with native `XF86Calculator` handling (GNOME, KDE,
//! XFCE) keep working without double-launching, while minimal compositors
//! (`niri`, `sway`, `Hyprland`, etc.) can opt into [`HotkeyAction::OpenCalculator`].

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

/// Maximum allowed byte length of a custom shell command.
pub const MAX_CUSTOM_COMMAND_BYTES: usize = 1024;

/// Settings key under which the actions object is stored.
pub const SETTINGS_KEY: &str = "hotkey_actions";

/// Allowlist of calculator binaries launched directly (without a shell) when
/// [`HotkeyAction::OpenCalculator`] is triggered.
pub const CALCULATOR_ALLOWLIST: &[&str] = &[
    "qalculate-gtk",
    "gnome-calculator",
    "kcalc",
    "kalk",
    "galculator",
    "speedcrunch",
    "mate-calc",
    "xcalc",
];

/// Return the first installed executable from [`CALCULATOR_ALLOWLIST`] found in `PATH`.
pub fn detect_installed_calculator() -> Option<&'static str> {
    let path_var = std::env::var_os("PATH")?;
    detect_calculator_in_paths(&path_var)
}

fn detect_calculator_in_paths(path_var: &std::ffi::OsStr) -> Option<&'static str> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    for bin in CALCULATOR_ALLOWLIST {
        for dir in std::env::split_paths(path_var) {
            let candidate = dir.join(bin);
            let Ok(meta) = std::fs::metadata(&candidate) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            #[cfg(unix)]
            if meta.permissions().mode() & 0o111 == 0 {
                continue;
            }
            return Some(bin);
        }
    }
    None
}

/// Action performed when the OMEN key, Calculator key, or a P1-P6 macro key is pressed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HotkeyAction {
    /// Hardware/DE default: F13-F18 passthrough for P keys, launch GUI for OMEN,
    /// desktop-environment native handling for Calculator.
    #[default]
    Default,
    /// Launch the Omen Space GUI.
    OpenGui,
    /// Toggle the Quick HUD overlay.
    ToggleOverlay,
    /// Cycle through the available power profiles.
    CyclePowerProfile,
    /// Launch an installed calculator from [`CALCULATOR_ALLOWLIST`] without a shell.
    OpenCalculator,
    /// Run a user-supplied shell command.
    RunCommand { command: String },
    /// Ignore the key press entirely.
    Disabled,
}

impl HotkeyAction {
    /// Validate the action payload (only custom commands can be invalid).
    pub fn validate(&self) -> Result<(), String> {
        if let Self::RunCommand { command } = self {
            let trimmed = command.trim();
            if trimmed.is_empty() {
                return Err("Custom command must not be empty".to_string());
            }
            if command.len() > MAX_CUSTOM_COMMAND_BYTES {
                return Err(format!(
                    "Custom command exceeds {MAX_CUSTOM_COMMAND_BYTES} bytes ({} bytes)",
                    command.len()
                ));
            }
            if command.contains('\0') {
                return Err("Custom command must not contain NUL bytes".to_string());
            }
        }
        Ok(())
    }

    /// True when the action replaces the hardware macro slot with a
    /// software-handled action.
    pub fn is_custom_software_action(&self) -> bool {
        !matches!(self, Self::Default)
    }
}

/// Per-key software actions for the OMEN key, Calculator key, and P1-P6.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyActionsConfig {
    pub omen: HotkeyAction,
    pub calc: HotkeyAction,
    pub p1: HotkeyAction,
    pub p2: HotkeyAction,
    pub p3: HotkeyAction,
    pub p4: HotkeyAction,
    pub p5: HotkeyAction,
    pub p6: HotkeyAction,
}

impl HotkeyActionsConfig {
    /// Resolve an action by key name (`"omen"`, `"calc"`, `"p1"`..`"p6"`).
    /// Unknown keys (including `"overlay"`) return `None`.
    pub fn action_for_key(&self, key_name: &str) -> Option<HotkeyAction> {
        match key_name.trim().to_ascii_lowercase().as_str() {
            "omen" => Some(self.omen.clone()),
            "calc" => Some(self.calc.clone()),
            "p1" => Some(self.p1.clone()),
            "p2" => Some(self.p2.clone()),
            "p3" => Some(self.p3.clone()),
            "p4" => Some(self.p4.clone()),
            "p5" => Some(self.p5.clone()),
            "p6" => Some(self.p6.clone()),
            _ => None,
        }
    }

    /// Resolve an action by zero-based P-key index (`0..=5`).
    pub fn action_for_p_index(&self, index: usize) -> Option<&HotkeyAction> {
        match index {
            0 => Some(&self.p1),
            1 => Some(&self.p2),
            2 => Some(&self.p3),
            3 => Some(&self.p4),
            4 => Some(&self.p5),
            5 => Some(&self.p6),
            _ => None,
        }
    }

    /// Set the action for a zero-based P-key index (`0..=5`).
    pub fn set_action_for_p_index(&mut self, index: usize, action: HotkeyAction) {
        match index {
            0 => self.p1 = action,
            1 => self.p2 = action,
            2 => self.p3 = action,
            3 => self.p4 = action,
            4 => self.p5 = action,
            5 => self.p6 = action,
            _ => {}
        }
    }

    /// Read actions from a parsed `settings.json` value, falling back to
    /// defaults for missing or invalid entries. Each key is parsed
    /// independently so one unknown/invalid action does not reset its siblings.
    pub fn from_settings(json: &Value) -> Self {
        let Some(actions) = json.get(SETTINGS_KEY).and_then(Value::as_object) else {
            return Self::default();
        };
        let parse = |key: &str| -> HotkeyAction {
            actions
                .get(key)
                .cloned()
                .and_then(|v| serde_json::from_value::<HotkeyAction>(v).ok())
                .unwrap_or_default()
        };
        let raw = Self {
            omen: parse("omen"),
            calc: parse("calc"),
            p1: parse("p1"),
            p2: parse("p2"),
            p3: parse("p3"),
            p4: parse("p4"),
            p5: parse("p5"),
            p6: parse("p6"),
        };
        raw.sanitized()
    }

    /// Persist actions into a `settings.json` object.
    pub fn write_settings(&self, json: &mut Value) {
        if let (Ok(value), Some(obj)) = (serde_json::to_value(self), json.as_object_mut()) {
            obj.insert(SETTINGS_KEY.to_string(), value);
        }
    }

    /// Path to the per-user `settings.json`, if `HOME` is set.
    pub fn user_settings_path() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config/omenspace/settings.json"))
    }

    /// Load actions from `~/.config/omenspace/settings.json`.
    pub fn load_from_user_settings() -> Self {
        let Some(path) = Self::user_settings_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(json) = serde_json::from_str::<Value>(&raw) else {
            return Self::default();
        };
        Self::from_settings(&json)
    }

    /// Save actions into `~/.config/omenspace/settings.json`, preserving
    /// any other keys already present in the file, using an atomic `0600`
    /// temp-file write and rename.
    pub fn save_to_user_settings(&self) -> Result<(), String> {
        let Some(path) = Self::user_settings_path() else {
            return Err("HOME is not set".to_string());
        };
        self.save_to_path(&path)
    }

    pub fn save_to_path(&self, path: &std::path::Path) -> Result<(), String> {
        let mut json: Value = match fs::read_to_string(path) {
            Ok(raw) => {
                let parsed = serde_json::from_str::<Value>(&raw)
                    .map_err(|e| format!("Failed to parse {}: {e}", path.display()))?;
                if !parsed.is_object() {
                    return Err(format!(
                        "Refusing to overwrite {}: root is not a JSON object",
                        path.display()
                    ));
                }
                parsed
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Value::Object(serde_json::Map::new())
            }
            Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
        };
        self.write_settings(&mut json);
        let body = serde_json::to_string_pretty(&json)
            .map_err(|e| format!("Failed to serialize settings: {e}"))?;
        crate::write_atomic_private(path, body.as_bytes())
            .map_err(|e| format!("Failed to write {}: {e}", path.display()))
    }

    /// Replace any invalid custom command actions with `Disabled` so
    /// malformed settings never reach the tray.
    fn sanitized(mut self) -> Self {
        for action in [
            &mut self.omen,
            &mut self.calc,
            &mut self.p1,
            &mut self.p2,
            &mut self.p3,
            &mut self.p4,
            &mut self.p5,
            &mut self.p6,
        ] {
            if action.validate().is_err() {
                *action = HotkeyAction::Disabled;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_settings_json() {
        let mut cfg = HotkeyActionsConfig {
            omen: HotkeyAction::OpenGui,
            calc: HotkeyAction::OpenCalculator,
            ..Default::default()
        };
        cfg.set_action_for_p_index(0, HotkeyAction::ToggleOverlay);
        cfg.set_action_for_p_index(1, HotkeyAction::CyclePowerProfile);
        cfg.set_action_for_p_index(
            2,
            HotkeyAction::RunCommand {
                command: "notify-send hello".to_string(),
            },
        );
        cfg.set_action_for_p_index(5, HotkeyAction::Disabled);

        let mut json = json!({ "overlay_hotkey": "Shift+F2" });
        cfg.write_settings(&mut json);
        // Unrelated settings are preserved.
        assert_eq!(json["overlay_hotkey"], json!("Shift+F2"));

        let restored = HotkeyActionsConfig::from_settings(&json);
        assert_eq!(restored, cfg);
        assert_eq!(restored.action_for_key("omen"), Some(HotkeyAction::OpenGui));
        assert_eq!(
            restored.action_for_key("p1"),
            Some(HotkeyAction::ToggleOverlay)
        );
        assert_eq!(
            restored.action_for_p_index(1),
            Some(&HotkeyAction::CyclePowerProfile)
        );
        assert_eq!(restored.action_for_key("p6"), Some(HotkeyAction::Disabled));
        assert_eq!(
            restored.action_for_key("calc"),
            Some(HotkeyAction::OpenCalculator)
        );
        assert_eq!(restored.action_for_key("overlay"), None);
    }

    #[cfg(unix)]
    #[test]
    fn detect_calculator_respects_allowlist_and_exec_bit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("omen-calc-detect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Non-executable file and unknown binary are skipped.
        let not_exec = dir.join("qalculate-gtk");
        fs::write(&not_exec, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&not_exec, fs::Permissions::from_mode(0o644)).unwrap();
        let unknown = dir.join("evil-calc");
        fs::write(&unknown, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&unknown, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(detect_calculator_in_paths(dir.as_os_str()), None);

        // Lower-priority executable is picked when higher-priority is absent/non-exec.
        let gnome = dir.join("gnome-calculator");
        fs::write(&gnome, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&gnome, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            detect_calculator_in_paths(dir.as_os_str()),
            Some("gnome-calculator")
        );

        // Higher-priority executable wins.
        fs::set_permissions(&not_exec, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            detect_calculator_in_paths(dir.as_os_str()),
            Some("qalculate-gtk")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_empty_and_oversized_commands() {
        assert!(
            HotkeyAction::RunCommand {
                command: "   ".to_string()
            }
            .validate()
            .is_err()
        );
        assert!(
            HotkeyAction::RunCommand {
                command: "x".repeat(MAX_CUSTOM_COMMAND_BYTES + 1)
            }
            .validate()
            .is_err()
        );
        assert!(
            HotkeyAction::RunCommand {
                command: "echo\0hi".to_string()
            }
            .validate()
            .is_err()
        );
        assert!(
            HotkeyAction::RunCommand {
                command: "notify-send ok".to_string()
            }
            .validate()
            .is_ok()
        );

        // Invalid persisted commands are sanitized to Disabled.
        let json = json!({
            "hotkey_actions": {
                "p1": { "action": "run_command", "command": "" }
            }
        });
        let cfg = HotkeyActionsConfig::from_settings(&json);
        assert_eq!(cfg.p1, HotkeyAction::Disabled);
        assert!(HotkeyAction::OpenGui.is_custom_software_action());
        assert!(!HotkeyAction::Default.is_custom_software_action());
    }

    #[cfg(unix)]
    #[test]
    fn save_to_path_writes_atomically_with_mode_0600() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("omen-hotkey-atomic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let cfg = HotkeyActionsConfig {
            omen: HotkeyAction::CyclePowerProfile,
            ..Default::default()
        };
        cfg.save_to_path(&path).expect("save settings");

        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let raw = fs::read_to_string(&path).expect("read back");
        let parsed: Value = serde_json::from_str(&raw).expect("parse json");
        assert_eq!(
            HotkeyActionsConfig::from_settings(&parsed).omen,
            HotkeyAction::CyclePowerProfile
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_path_preserves_existing_and_errors_on_corrupt_json() {
        let dir = std::env::temp_dir().join(format!("omen-hotkey-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Corrupt JSON: return Err and leave original file untouched.
        let corrupt = dir.join("settings.json");
        fs::write(&corrupt, "{ not valid json").unwrap();
        let cfg = HotkeyActionsConfig {
            omen: HotkeyAction::OpenGui,
            ..Default::default()
        };
        assert!(cfg.save_to_path(&corrupt).is_err());
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{ not valid json");

        // Non-object JSON root: return Err and leave original file untouched.
        let array_root = dir.join("array.json");
        fs::write(&array_root, "[1, 2, 3]").unwrap();
        assert!(cfg.save_to_path(&array_root).is_err());
        assert_eq!(fs::read_to_string(&array_root).unwrap(), "[1, 2, 3]");

        // Preserves unrelated keys and supports extensionless filenames.
        let plain = dir.join("settings");
        fs::write(&plain, r#"{"overlay_hotkey":"Shift+F2"}"#).unwrap();
        cfg.save_to_path(&plain).expect("save extensionless");
        let parsed: Value =
            serde_json::from_str(&fs::read_to_string(&plain).unwrap()).expect("parse");
        assert_eq!(parsed["overlay_hotkey"], json!("Shift+F2"));
        assert_eq!(
            HotkeyActionsConfig::from_settings(&parsed).omen,
            HotkeyAction::OpenGui
        );
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "no temp files should remain");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn from_settings_falls_back_per_key() {
        let json = json!({
            "hotkey_actions": {
                "omen": { "action": "open_gui" },
                "p1": { "action": "launch_rockets" },
                "p2": { "action": "toggle_overlay" },
                "p3": { "action": 42 }
            }
        });
        let cfg = HotkeyActionsConfig::from_settings(&json);
        assert_eq!(cfg.omen, HotkeyAction::OpenGui);
        assert_eq!(cfg.p1, HotkeyAction::Default);
        assert_eq!(cfg.p2, HotkeyAction::ToggleOverlay);
        assert_eq!(cfg.p3, HotkeyAction::Default);
        assert_eq!(cfg.p4, HotkeyAction::Default);
    }
}
