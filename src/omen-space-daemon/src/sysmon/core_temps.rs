//! The temperature of each CPU core. On AMD it is each chiplet instead, as the kernel has no
//! readings for single cores there.
//!
//! This is for display only. Fan curves use the sensor for the whole CPU, so that one hot core
//! doesn't make the fans surge.
//!
//! A core that was seen once stays in the list, even while it has no reading because it is
//! switched off or too cool to measure. Otherwise the app would give the cores after it the
//! wrong numbers.
//!
//! The functions take the `/sys` folder as a parameter, so that the tests can use a fake one.

use omen_types::{CoreKind, CoreTemp};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sensors can appear while the daemon runs, when a core is switched on or the kernel driver
/// loads late. So it looks for them again now and then, as part of a normal reading.
const RESCAN_EVERY: Duration = Duration::from_secs(10);

static KNOWN_SENSORS: Mutex<KnownSensors> = Mutex::new(KnownSensors {
    sensors: Vec::new(),
    last_scan: None,
});

/// The current temperature of every core or chiplet, in the order of the kernel's numbers.
pub(crate) fn current_core_temps() -> Vec<CoreTemp> {
    let mut known = KNOWN_SENSORS.lock().unwrap_or_else(|e| e.into_inner());
    known.read_temps(Path::new("/sys"), Instant::now())
}

/// Every sensor seen since the daemon started.
#[derive(Default)]
struct KnownSensors {
    sensors: Vec<CoreSensor>,
    last_scan: Option<Instant>,
}

struct CoreSensor {
    /// The kernel's name for it, "Core 4" on Intel or "Tccd1" on AMD.
    label: String,
    /// The number in the label. On Intel this is the core ID.
    number: u32,
    kind: CoreKind,
    /// The file with the temperature. `None` if the last scan didn't find the sensor.
    input: Option<PathBuf>,
}

impl KnownSensors {
    /// The temperature of every known sensor. Looks for new ones first if it is time to.
    fn read_temps(&mut self, sys: &Path, now: Instant) -> Vec<CoreTemp> {
        let scan_is_due = self
            .last_scan
            .is_none_or(|last| now.duration_since(last) >= RESCAN_EVERY);
        if scan_is_due {
            self.merge(find_sensors(sys));
            self.last_scan = Some(now);
        }
        self.sensors.iter().map(CoreSensor::read_temp).collect()
    }

    /// Takes over the result of a scan, without dropping the sensors that are gone.
    fn merge(&mut self, found: Vec<CoreSensor>) {
        // Some kernels before 6.8 can give the file of a missing sensor to another core, so
        // only read files that this scan has found.
        for known in &mut self.sensors {
            known.input = None;
        }
        for sensor in found {
            let known = self
                .sensors
                .iter_mut()
                .find(|known| known.label == sensor.label);
            match known {
                Some(known) => *known = sensor,
                None => self.sensors.push(sensor),
            }
        }
        self.sensors.sort_by_key(|sensor| sensor.number);
    }
}

impl CoreSensor {
    fn read_temp(&self) -> CoreTemp {
        let millidegrees: Option<i32> = self
            .input
            .as_deref()
            .and_then(|file| read_trimmed(file)?.parse().ok());
        CoreTemp {
            label: self.label.clone(),
            kind: self.kind,
            temp_c: millidegrees.map(|t| t / 1000),
        }
    }
}

// ── Finding the sensors ──────────────────────────────────────────────────────

fn find_sensors(sys: &Path) -> Vec<CoreSensor> {
    let mut found = Vec::new();
    for hwmon in entries(&sys.join("class/hwmon")) {
        match read_trimmed(&hwmon.join("name")).as_deref() {
            Some("coretemp") => found.extend(intel_cores(sys, &hwmon)),
            Some("k10temp" | "zenpower") => found.extend(amd_chiplets(&hwmon)),
            _ => {}
        }
    }
    found
}

fn intel_cores(sys: &Path, hwmon: &Path) -> Vec<CoreSensor> {
    let p_cores = core_ids(sys, "cpu_core");
    let mut e_cores = core_ids(sys, "cpu_atom");
    // Some CPUs list their low-power E-cores separately.
    e_cores.extend(core_ids(sys, "cpu_lowpower"));

    sensors_labelled("Core ", hwmon, |core_id| {
        if p_cores.contains(&core_id) {
            CoreKind::Performance
        } else if e_cores.contains(&core_id) {
            CoreKind::Efficiency
        } else {
            CoreKind::Core
        }
    })
}

fn amd_chiplets(hwmon: &Path) -> Vec<CoreSensor> {
    let chiplets = sensors_labelled("Tccd", hwmon, |_| CoreKind::Chiplet);
    // A single chiplet says no more than the CPU temperature already does.
    if chiplets.len() == 1 {
        return Vec::new();
    }
    chiplets
}

/// The sensors in a hwmon folder whose label is `prefix` and a number. This leaves out the
/// ones for the whole CPU, like "Package id 0" or "Tctl".
///
/// Each sensor is a pair of files. For example, `temp6_label` says "Core 4", and `temp6_input`
/// has the temperature of that core in thousandths of a degree.
fn sensors_labelled(
    prefix: &str,
    hwmon: &Path,
    kind_of: impl Fn(u32) -> CoreKind,
) -> Vec<CoreSensor> {
    let sensor_of = |file: PathBuf| {
        let temp_n = file.file_name()?.to_str()?.strip_suffix("_label")?;
        let label = read_trimmed(&file)?;
        let number = label.strip_prefix(prefix)?.parse().ok()?;
        Some(CoreSensor {
            label,
            number,
            kind: kind_of(number),
            input: Some(hwmon.join(format!("{temp_n}_input"))),
        })
    };
    entries(hwmon).filter_map(sensor_of).collect()
}

/// The core IDs in one of the lists that tell P-cores from E-cores, `/sys/devices/<list>/cpus`.
/// Empty if there is no such list, as on CPUs with only one kind of core.
///
/// The lists have logical CPU numbers, of which a core can have two. The labels of the sensors
/// have core IDs, so each number has to be looked up.
fn core_ids(sys: &Path, list: &str) -> Vec<u32> {
    let cpus = read_trimmed(&sys.join("devices").join(list).join("cpus")).unwrap_or_default();
    parse_cpu_list(&cpus)
        .filter_map(|cpu| {
            let file = format!("devices/system/cpu/cpu{cpu}/topology/core_id");
            read_trimmed(&sys.join(file))?.parse().ok()
        })
        .collect()
}

/// "0-3,14" stands for 0, 1, 2, 3 and 14.
fn parse_cpu_list(list: &str) -> impl Iterator<Item = u32> + '_ {
    list.split(',')
        .filter_map(|part| {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            Some(first.parse().ok()?..=last.parse().ok()?)
        })
        .flatten()
}

fn read_trimmed(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

/// Everything in a folder, or nothing if it can't be read.
fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use CoreKind::{Chiplet, Core, Efficiency, Performance};

    /// A fake `/sys` folder, deleted at the end of the test.
    struct FakeSys(PathBuf);

    impl FakeSys {
        fn new(test: &str) -> Self {
            let name = format!("omen-cores-{}-{test}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&folder);
            Self(folder)
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!("{text}\n")).unwrap();
        }

        /// Each sensor is the N in `tempN`, the label, and thousandths of a degree.
        fn add_sensors(&self, driver: &str, sensors: &[(u32, &str, i32)]) {
            let hwmon = format!("class/hwmon/{driver}");
            self.write(&format!("{hwmon}/name"), driver);
            for (n, label, millidegrees) in sensors {
                self.write(&format!("{hwmon}/temp{n}_label"), label);
                self.write(&format!("{hwmon}/temp{n}_input"), &millidegrees.to_string());
            }
        }

        fn remove_sensor(&self, driver: &str, n: u32) {
            for file in ["label", "input"] {
                let file = format!("class/hwmon/{driver}/temp{n}_{file}");
                fs::remove_file(self.0.join(file)).unwrap();
            }
        }

        /// Each pair is a logical CPU and the ID of its core.
        fn add_cpus(&self, cpus: &[(u32, u32)]) {
            for (cpu, core_id) in cpus {
                let file = format!("devices/system/cpu/cpu{cpu}/topology/core_id");
                self.write(&file, &core_id.to_string());
            }
        }

        fn first_reading(&self) -> Vec<CoreTemp> {
            KnownSensors::default().read_temps(&self.0, Instant::now())
        }
    }

    impl Drop for FakeSys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn core_temp(label: &str, kind: CoreKind, temp_c: Option<i32>) -> CoreTemp {
        CoreTemp {
            label: label.into(),
            kind,
            temp_c,
        }
    }

    #[test]
    fn p_cores_and_e_cores_are_told_apart() {
        // An i7-13700HX numbers its P-cores 0, 4, 8 and so on, and its E-cores 32, 33, 34.
        let sys = FakeSys::new("hybrid");
        sys.add_sensors(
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
        sys.add_cpus(&[(0, 0), (1, 0), (2, 4), (3, 4), (14, 28), (16, 32), (17, 33)]);
        assert_eq!(
            sys.first_reading(),
            [
                core_temp("Core 0", Performance, Some(61)),
                core_temp("Core 4", Performance, Some(69)),
                core_temp("Core 28", Performance, Some(64)),
                core_temp("Core 32", Efficiency, Some(55)),
                core_temp("Core 33", Efficiency, Some(56)),
            ]
        );
    }

    #[test]
    fn low_power_e_cores_count_as_e_cores() {
        // A Core Ultra 7 255H has two of them, in a list of their own.
        let sys = FakeSys::new("low-power");
        sys.add_sensors(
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
        sys.add_cpus(&[(0, 0), (6, 16), (14, 32)]);
        assert_eq!(
            sys.first_reading(),
            [
                core_temp("Core 0", Performance, Some(50)),
                core_temp("Core 16", Efficiency, Some(47)),
                core_temp("Core 32", Efficiency, Some(41)),
            ]
        );
    }

    #[test]
    fn cores_are_sorted_by_number() {
        // A CPU with one kind of core, next to a driver that has nothing to do with it.
        let sys = FakeSys::new("sorted");
        sys.add_sensors("acpitz", &[(1, "Core 7", 40_000)]);
        sys.add_sensors(
            "coretemp",
            &[
                (12, "Core 10", 51_000),
                (3, "Core 1", 52_000),
                (4, "Core 2", 53_999),
            ],
        );
        sys.add_cpus(&[(1, 1), (2, 2), (10, 10)]);
        assert_eq!(
            sys.first_reading(),
            [
                core_temp("Core 1", Core, Some(52)),
                core_temp("Core 2", Core, Some(53)),
                core_temp("Core 10", Core, Some(51)),
            ]
        );
    }

    #[test]
    fn amd_chiplets_are_only_listed_if_there_are_several() {
        let sys = FakeSys::new("amd");
        sys.add_sensors("k10temp", &[(1, "Tctl", 60_000), (3, "Tccd1", 58_000)]);
        assert_eq!(sys.first_reading(), []);

        sys.add_sensors("k10temp", &[(4, "Tccd2", 49_500)]);
        assert_eq!(
            sys.first_reading(),
            [
                core_temp("Tccd1", Chiplet, Some(58)),
                core_temp("Tccd2", Chiplet, Some(49)),
            ]
        );
    }

    #[test]
    fn a_core_that_is_too_cool_to_measure_stays_in_the_list() {
        let sys = FakeSys::new("too-cool");
        sys.add_sensors("coretemp", &[(2, "Core 0", 0), (3, "Core 1", 51_000)]);
        // The sensor is still there, but reading it fails.
        fs::remove_file(sys.0.join("class/hwmon/coretemp/temp2_input")).unwrap();
        assert_eq!(
            sys.first_reading(),
            [
                core_temp("Core 0", Core, None),
                core_temp("Core 1", Core, Some(51)),
            ]
        );
    }

    #[test]
    fn sensors_that_appear_later_are_found() {
        let sys = FakeSys::new("later");
        let start = Instant::now();
        let mut known = KnownSensors::default();
        let mut temps_after = |time: Duration| known.read_temps(&sys.0, start + time);

        // The kernel driver isn't loaded yet.
        assert_eq!(temps_after(Duration::ZERO), []);

        // Now it is, but Core 1 is switched off. The others are there after the next scan.
        sys.add_sensors("coretemp", &[(2, "Core 0", 50_000), (4, "Core 2", 52_000)]);
        assert_eq!(temps_after(RESCAN_EVERY / 2), []);
        assert_eq!(
            temps_after(RESCAN_EVERY),
            [
                core_temp("Core 0", Core, Some(50)),
                core_temp("Core 2", Core, Some(52)),
            ]
        );

        // Core 1 is switched on.
        sys.add_sensors("coretemp", &[(3, "Core 1", 51_000)]);
        assert_eq!(
            temps_after(2 * RESCAN_EVERY),
            [
                core_temp("Core 0", Core, Some(50)),
                core_temp("Core 1", Core, Some(51)),
                core_temp("Core 2", Core, Some(52)),
            ]
        );
    }

    #[test]
    fn a_core_that_is_switched_off_stays_in_the_list() {
        let sys = FakeSys::new("switched-off");
        sys.add_sensors(
            "coretemp",
            &[
                (2, "Core 0", 50_000),
                (3, "Core 1", 51_000),
                (4, "Core 2", 52_000),
            ],
        );
        let start = Instant::now();
        let mut known = KnownSensors::default();
        let mut temps_after = |time: Duration| known.read_temps(&sys.0, start + time);
        temps_after(Duration::ZERO);

        // Core 1 is switched off. That shows at once, and the next scan doesn't drop it.
        sys.remove_sensor("coretemp", 3);
        let core_1_off = [
            core_temp("Core 0", Core, Some(50)),
            core_temp("Core 1", Core, None),
            core_temp("Core 2", Core, Some(52)),
        ];
        assert_eq!(temps_after(RESCAN_EVERY / 2), core_1_off);
        assert_eq!(temps_after(RESCAN_EVERY), core_1_off);

        // Core 2 gets the file that Core 1 had, as some kernels before 6.8 do.
        sys.remove_sensor("coretemp", 4);
        sys.add_sensors("coretemp", &[(3, "Core 2", 62_000)]);
        assert_eq!(
            temps_after(2 * RESCAN_EVERY),
            [
                core_temp("Core 0", Core, Some(50)),
                core_temp("Core 1", Core, None),
                core_temp("Core 2", Core, Some(62)),
            ]
        );
    }
}
