//! Temperatures of single CPU cores, or of chiplets on AMD. For display only: fan
//! curves use the package sensor, so that one hot core doesn't make the fans surge.

use omen_types::{CoreKind, CoreTemp};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often to look for sensors again. They come and go with the kernel driver, and with
/// each core that is switched on or off.
const RESCAN_EVERY: Duration = Duration::from_secs(10);

struct CoreSensor {
    number: u32,
    label: String,
    kind: CoreKind,
    /// `None` if the last scan didn't find the sensor, as for a core that is switched off.
    path: Option<PathBuf>,
}

/// The sensors seen since the daemon started, in the order of their numbers.
#[derive(Default)]
struct CoreSensors {
    sensors: Vec<CoreSensor>,
    last_scan: Option<Instant>,
}

static CORE_SENSORS: Mutex<CoreSensors> = Mutex::new(CoreSensors {
    sensors: Vec::new(),
    last_scan: None,
});

/// The current temperature of every core, or of every chiplet if there are several.
pub(crate) fn current_core_temps() -> Vec<CoreTemp> {
    let mut sensors = CORE_SENSORS.lock().unwrap_or_else(|e| e.into_inner());
    sensors.temps(Path::new("/sys"), Instant::now())
}

impl CoreSensors {
    /// A sensor without a reading keeps its place, because clients number cores by their
    /// order. The kernel has none for a core that is switched off or too cool to measure.
    fn temps(&mut self, sys: &Path, now: Instant) -> Vec<CoreTemp> {
        let due = |last| now.duration_since(last) >= RESCAN_EVERY;
        if self.last_scan.is_none_or(due) {
            self.update(find_core_sensors(sys));
            self.last_scan = Some(now);
        }
        let read_temp = |path: &PathBuf| read(path)?.parse::<i32>().ok();
        self.sensors
            .iter()
            .map(|sensor| CoreTemp {
                label: sensor.label.clone(),
                kind: sensor.kind,
                temp_c: sensor.path.as_ref().and_then(read_temp).map(|t| t / 1000),
            })
            .collect()
    }

    /// Takes over what a scan found. Sensors it didn't find stay, but are no longer read:
    /// some kernels before 6.8 can give their files to another core.
    fn update(&mut self, found: Vec<CoreSensor>) {
        for old in std::mem::replace(&mut self.sensors, found) {
            if self.sensors.iter().all(|new| new.label != old.label) {
                self.sensors.push(CoreSensor { path: None, ..old });
            }
        }
        self.sensors.sort_by_key(|sensor| sensor.number);
    }
}

/// Every core or chiplet sensor that is there now, under `sys` (`/sys`).
fn find_core_sensors(sys: &Path) -> Vec<CoreSensor> {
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
            let path = Some(hwmon.join(format!("{sensor}_input")));
            found.push(CoreSensor {
                number,
                label,
                kind,
                path,
            });
        }
    }
    // One chiplet says no more than the CPU temperature already does.
    if found.len() == 1 && found[0].kind == CoreKind::Chiplet {
        found.clear();
    }
    found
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

        fn remove(&self, n: u32, temp: u32) {
            for file in ["label", "input"] {
                let path = format!("class/hwmon/hwmon{n}/temp{temp}_{file}");
                fs::remove_file(self.0.join(path)).unwrap();
            }
        }

        fn temps(&self) -> Vec<(String, CoreKind, Option<i32>)> {
            tuples(CoreSensors::default().temps(&self.0, Instant::now()))
        }
    }

    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tuples(temps: Vec<CoreTemp>) -> Vec<(String, CoreKind, Option<i32>)> {
        let tuple = |t: CoreTemp| (t.label, t.kind, t.temp_c);
        temps.into_iter().map(tuple).collect()
    }

    fn off(label: &str, kind: CoreKind) -> (String, CoreKind, Option<i32>) {
        (label.to_string(), kind, None)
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
        fs::remove_file(sys.0.join("class/hwmon/hwmon1/temp2_input")).unwrap();
        assert_eq!(
            sys.temps(),
            [
                off("Core 0", CoreKind::Core),
                core("Core 1", CoreKind::Core, 51),
            ]
        );
    }

    #[test]
    fn sensors_that_appear_later_are_found() {
        let sys = Sys::new("late");
        let mut sensors = CoreSensors::default();
        let start = Instant::now();
        let mut temps = |scans: u32| tuples(sensors.temps(&sys.0, start + scans * RESCAN_EVERY));
        assert_eq!(temps(0), [], "the kernel driver isn't loaded yet");

        // It is now, but Core 1 is switched off.
        sys.hwmon(
            3,
            "coretemp",
            &[(2, "Core 0", 50_000), (4, "Core 2", 52_000)],
        );
        assert_eq!(temps(0), [], "sensors are not looked up for every reading");
        let core_0 = core("Core 0", CoreKind::Core, 50);
        let core_2 = core("Core 2", CoreKind::Core, 52);
        assert_eq!(temps(1), [core_0.clone(), core_2.clone()]);

        sys.hwmon(3, "coretemp", &[(3, "Core 1", 51_000)]);
        assert_eq!(
            temps(2),
            [core_0, core("Core 1", CoreKind::Core, 51), core_2]
        );
    }

    #[test]
    fn a_core_that_is_switched_off_keeps_its_place() {
        let sys = Sys::new("off");
        sys.hwmon(
            3,
            "coretemp",
            &[
                (2, "Core 0", 50_000),
                (3, "Core 1", 51_000),
                (4, "Core 2", 52_000),
            ],
        );
        let mut sensors = CoreSensors::default();
        let start = Instant::now();
        let mut temps = |scans: u32| tuples(sensors.temps(&sys.0, start + scans * RESCAN_EVERY));
        temps(0);
        let core_0 = core("Core 0", CoreKind::Core, 50);
        let core_1_off = off("Core 1", CoreKind::Core);

        sys.remove(3, 3);
        let core_2 = core("Core 2", CoreKind::Core, 52);
        assert_eq!(
            temps(0),
            [core_0.clone(), core_1_off.clone(), core_2.clone()]
        );
        assert_eq!(temps(1), [core_0.clone(), core_1_off.clone(), core_2]);

        // Some kernels before 6.8 give its file to another core that comes back first.
        sys.remove(3, 4);
        sys.hwmon(3, "coretemp", &[(3, "Core 2", 62_000)]);
        let core_2 = core("Core 2", CoreKind::Core, 62);
        assert_eq!(temps(2), [core_0, core_1_off, core_2]);
    }
}
