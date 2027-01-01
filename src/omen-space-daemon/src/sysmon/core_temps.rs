//! Temperatures of single CPU cores, or of chiplets on AMD. For display only: fan
//! curves use the package sensor, so that one hot core doesn't make the fans surge.

use omen_types::{CoreKind, CoreTemp};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreSensor {
    path: PathBuf,
    label: String,
    kind: CoreKind,
}

/// Every core or chiplet sensor under `sys` (`/sys`), in the order of their numbers.
pub(crate) fn find_core_sensors(sys: &Path) -> Vec<CoreSensor> {
    let performance = core_ids(sys, "cpu_core");
    let mut efficiency = core_ids(sys, "cpu_atom");
    // Low-power efficiency cores, which some CPUs list separately.
    efficiency.extend(core_ids(sys, "cpu_lowpower"));
    let mut found = Vec::new();
    for hwmon in entries(&sys.join("class/hwmon")) {
        let prefix = match read(&hwmon.join("name")).as_deref() {
            Some("coretemp") => "Core ",
            Some("k10temp" | "zenpower") => "Tccd",
            _ => continue,
        };
        for file in entries(&hwmon) {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let Some(sensor) = name.strip_suffix("_label") else {
                continue;
            };
            let Some(label) = read(&file) else { continue };
            let number = label.strip_prefix(prefix).and_then(|n| n.parse().ok());
            let Some(number) = number else { continue };
            let kind = if prefix == "Tccd" {
                CoreKind::Chiplet
            } else if performance.contains(&number) {
                CoreKind::Performance
            } else if efficiency.contains(&number) {
                CoreKind::Efficiency
            } else {
                CoreKind::Core
            };
            let path = hwmon.join(format!("{sensor}_input"));
            found.push((number, CoreSensor { path, label, kind }));
        }
    }
    // One chiplet says no more than the CPU temperature already does.
    if found.len() == 1 && found[0].1.kind == CoreKind::Chiplet {
        found.clear();
    }
    found.sort_by_key(|(number, _)| *number);
    found.into_iter().map(|(_, sensor)| sensor).collect()
}

/// A sensor without a reading keeps its place, because clients number cores by their order.
/// The kernel has none for a core that is switched off or too cool to measure.
pub(crate) fn read_core_temps(sensors: &[CoreSensor]) -> Vec<CoreTemp> {
    sensors
        .iter()
        .map(|sensor| {
            let milli = read(&sensor.path).and_then(|text| text.parse::<i32>().ok());
            CoreTemp {
                label: sensor.label.clone(),
                kind: sensor.kind,
                temp_c: milli.map(|milli| milli / 1000),
            }
        })
        .collect()
}

/// Core IDs of the CPUs that a hybrid Intel CPU lists under `devices/<pmu>`. Empty on
/// CPUs with one kind of core, which don't have these folders.
fn core_ids(sys: &Path, pmu: &str) -> Vec<u32> {
    let cpus = read(&sys.join("devices").join(pmu).join("cpus")).unwrap_or_default();
    cpus.split(',')
        .filter_map(|range| {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            Some(first.parse::<u32>().ok()?..=last.parse().ok()?)
        })
        .flatten()
        .filter_map(|cpu| {
            let id = format!("devices/system/cpu/cpu{cpu}/topology/core_id");
            read(&sys.join(id))?.parse().ok()
        })
        .collect()
}

fn read(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sys(PathBuf);

    impl Sys {
        fn new(tag: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("omen-cores-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            Self(root)
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("{text}\n")).unwrap();
        }

        /// A hwmon device with `(number, label, millidegrees)` sensors.
        fn hwmon(&self, n: u32, name: &str, sensors: &[(u32, &str, i32)]) {
            self.write(&format!("class/hwmon/hwmon{n}/name"), name);
            for (i, label, milli) in sensors {
                let temp = format!("class/hwmon/hwmon{n}/temp{i}");
                self.write(&format!("{temp}_label"), label);
                self.write(&format!("{temp}_input"), &milli.to_string());
            }
        }

        /// `(cpu, core_id)` pairs.
        fn cpus(&self, cpus: &[(u32, u32)]) {
            for (cpu, core) in cpus {
                self.write(
                    &format!("devices/system/cpu/cpu{cpu}/topology/core_id"),
                    &core.to_string(),
                );
            }
        }

        fn temps(&self) -> Vec<(String, CoreKind, Option<i32>)> {
            read_core_temps(&find_core_sensors(&self.0))
                .into_iter()
                .map(|t| (t.label, t.kind, t.temp_c))
                .collect()
        }
    }

    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn core(label: &str, kind: CoreKind, temp_c: i32) -> (String, CoreKind, Option<i32>) {
        (label.to_string(), kind, Some(temp_c))
    }

    #[test]
    fn hybrid_cpus_tell_performance_from_efficiency_cores() {
        // Numbered like an i7-13700HX: gaps between the P-cores, none between the E-cores.
        let sys = Sys::new("hybrid");
        sys.hwmon(
            9,
            "coretemp",
            &[
                (1, "Package id 0", 70_000),
                (2, "Core 0", 61_000),
                (6, "Core 4", 69_000),
                (30, "Core 28", 64_000),
                (34, "Core 32", 55_000),
                (35, "Core 33", 56_000),
            ],
        );
        sys.write("devices/cpu_core/cpus", "0-3,14");
        sys.write("devices/cpu_atom/cpus", "16-17");
        sys.cpus(&[(0, 0), (1, 0), (2, 4), (3, 4), (14, 28), (16, 32), (17, 33)]);
        assert_eq!(
            sys.temps(),
            [
                core("Core 0", CoreKind::Performance, 61),
                core("Core 4", CoreKind::Performance, 69),
                core("Core 28", CoreKind::Performance, 64),
                core("Core 32", CoreKind::Efficiency, 55),
                core("Core 33", CoreKind::Efficiency, 56),
            ]
        );
    }

    #[test]
    fn low_power_cores_count_as_efficiency_cores() {
        // Core Ultra 7 255H: the kernel lists its two low-power cores on their own.
        let sys = Sys::new("low-power");
        sys.hwmon(
            4,
            "coretemp",
            &[
                (2, "Core 0", 50_000),
                (18, "Core 16", 47_000),
                (34, "Core 32", 41_000),
            ],
        );
        sys.write("devices/cpu_core/cpus", "0");
        sys.write("devices/cpu_atom/cpus", "6");
        sys.write("devices/cpu_lowpower/cpus", "14");
        sys.cpus(&[(0, 0), (6, 16), (14, 32)]);
        assert_eq!(
            sys.temps(),
            [
                core("Core 0", CoreKind::Performance, 50),
                core("Core 16", CoreKind::Efficiency, 47),
                core("Core 32", CoreKind::Efficiency, 41),
            ]
        );
    }

    #[test]
    fn cores_of_one_kind_are_in_numeric_order() {
        let sys = Sys::new("plain");
        sys.hwmon(0, "acpitz", &[(1, "", 40_000)]);
        sys.hwmon(
            5,
            "coretemp",
            &[
                (12, "Core 10", 51_000),
                (3, "Core 1", 52_000),
                (4, "Core 2", 53_999),
            ],
        );
        sys.cpus(&[(1, 1), (2, 2), (10, 10)]);
        assert_eq!(
            sys.temps(),
            [
                core("Core 1", CoreKind::Core, 52),
                core("Core 2", CoreKind::Core, 53),
                core("Core 10", CoreKind::Core, 51),
            ]
        );
    }

    #[test]
    fn amd_chiplets_count_only_if_there_are_several() {
        let sys = Sys::new("amd");
        sys.hwmon(2, "k10temp", &[(1, "Tctl", 60_000), (3, "Tccd1", 58_000)]);
        assert_eq!(
            sys.temps(),
            [],
            "one chiplet says no more than the CPU sensor"
        );
        sys.hwmon(2, "k10temp", &[(4, "Tccd2", 49_500)]);
        assert_eq!(
            sys.temps(),
            [
                core("Tccd1", CoreKind::Chiplet, 58),
                core("Tccd2", CoreKind::Chiplet, 49),
            ]
        );
    }

    #[test]
    fn a_sensor_that_stops_answering_keeps_its_place() {
        let sys = Sys::new("gone");
        sys.hwmon(
            1,
            "coretemp",
            &[(2, "Core 0", 50_000), (3, "Core 1", 51_000)],
        );
        let sensors = find_core_sensors(&sys.0);
        assert_eq!(sensors.len(), 2);
        fs::remove_file(sys.0.join("class/hwmon/hwmon1/temp2_input")).unwrap();
        let temps = read_core_temps(&sensors);
        assert_eq!(temps.len(), 2);
        assert_eq!((temps[0].label.as_str(), temps[0].temp_c), ("Core 0", None));
        assert_eq!(temps[1].temp_c, Some(51));
    }
}
