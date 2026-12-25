use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FanPreset {
    pub name: String,
    pub points: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub linked_fans: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_points: Option<Vec<(f64, f64)>>,
}

impl FanPreset {
    /// Serialized GPU curve payload for `SaveCustomGpuCurve`.
    /// An empty string tells the daemon to drive both fans together from `points`
    /// using the hotter CPU/GPU temperature.
    pub fn gpu_curve_payload(&self) -> Option<String> {
        if self.linked_fans {
            return Some(String::new());
        }
        serde_json::to_string(self.gpu_points.as_ref().unwrap_or(&self.points)).ok()
    }
}

fn get_presets_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config/omenspace/fan_presets.json")
    } else {
        PathBuf::from("/tmp/fan_presets.json")
    }
}

pub fn load_presets() -> Vec<FanPreset> {
    let path = get_presets_path();
    if let Ok(content) = fs::read_to_string(&path) {
        serde_json::from_str(&content).unwrap_or_else(|_| Vec::new())
    } else {
        let default_quiet = FanPreset {
            name: "Quiet".to_string(),
            points: vec![
                (40.0, 0.0),
                (55.0, 15.0),
                (70.0, 35.0),
                (85.0, 60.0),
                (100.0, 100.0),
            ],
            linked_fans: false,
            gpu_points: None,
        };
        let defaults = vec![default_quiet];
        // Don't auto-save here to avoid permission issues if dir doesn't exist,
        // it will be saved if the user adds/removes presets.
        defaults
    }
}

pub fn save_presets(presets: &[FanPreset]) {
    let path = get_presets_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(presets) {
        let _ = fs::write(path, json);
    }
}

pub fn delete_preset(name: &str) {
    let mut presets = load_presets();
    let original_len = presets.len();
    presets.retain(|p| p.name != name);
    if presets.len() < original_len {
        save_presets(&presets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_preset_json_defaults_to_unlinked_without_gpu_points() {
        let raw = r#"[{"name":"Quiet","points":[[40.0,0.0],[100.0,100.0]]}]"#;
        let presets: Vec<FanPreset> = serde_json::from_str(raw).unwrap();
        assert_eq!(presets.len(), 1);
        assert!(!presets[0].linked_fans);
        assert_eq!(presets[0].gpu_points, None);
    }

    #[test]
    fn linked_preset_serializes_flag_and_emits_empty_gpu_payload() {
        let preset = FanPreset {
            name: "Shared".to_string(),
            points: vec![(40.0, 0.0), (100.0, 100.0)],
            linked_fans: true,
            gpu_points: None,
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"linked_fans\":true"));
        assert!(!json.contains("gpu_points"));
        assert_eq!(preset.gpu_curve_payload(), Some(String::new()));

        let linked_with_saved_gpu = FanPreset {
            name: "SharedKeepGpu".to_string(),
            points: vec![(40.0, 0.0), (100.0, 100.0)],
            linked_fans: true,
            gpu_points: Some(vec![(45.0, 20.0), (95.0, 100.0)]),
        };
        let kept_json = serde_json::to_string(&linked_with_saved_gpu).unwrap();
        assert!(kept_json.contains("\"linked_fans\":true"));
        assert!(kept_json.contains("\"gpu_points\""));
        assert_eq!(
            linked_with_saved_gpu.gpu_curve_payload(),
            Some(String::new())
        );
    }

    #[test]
    fn unlinked_preset_uses_gpu_points_or_falls_back_to_points() {
        let without_gpu = FanPreset {
            name: "Mirror".to_string(),
            points: vec![(40.0, 10.0), (100.0, 90.0)],
            linked_fans: false,
            gpu_points: None,
        };
        assert_eq!(
            without_gpu.gpu_curve_payload(),
            Some("[[40.0,10.0],[100.0,90.0]]".to_string())
        );

        let with_gpu = FanPreset {
            name: "Split".to_string(),
            points: vec![(40.0, 10.0), (100.0, 90.0)],
            linked_fans: false,
            gpu_points: Some(vec![(45.0, 20.0), (95.0, 100.0)]),
        };
        assert_eq!(
            with_gpu.gpu_curve_payload(),
            Some("[[45.0,20.0],[95.0,100.0]]".to_string())
        );
    }
}
