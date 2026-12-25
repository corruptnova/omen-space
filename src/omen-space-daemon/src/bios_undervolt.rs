//! CPU core voltage offset stored in the HP BIOS.
//!
//! Some HP BIOSes lock the voltage registers (MSR 0x150) at boot, so an offset
//! written at runtime is ignored. They apply an offset of their own first,
//! which Omen Gaming Hub sets over WMI. `hp-wmi` exposes it as
//! `cpu_core_voltage_offset_mv`, on boards where that has been verified.
//!
//! The BIOS keeps the value and applies it on every boot, so a change needs a
//! reboot and stays until it is changed again.

use std::path::{Path, PathBuf};

const SYSFS_PATH: &str = "/sys/devices/platform/hp-wmi/cpu_core_voltage_offset_mv";

/// Lowest offset accepted (mV); the driver enforces the same limit.
pub(crate) const MIN_MV: i32 = -200;

#[derive(Clone, Debug)]
pub(crate) struct BiosUndervolt {
    path: PathBuf,
}

impl BiosUndervolt {
    pub(crate) fn system() -> Self {
        Self::at(Path::new(SYSFS_PATH))
    }

    pub(crate) fn at(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }

    /// The offset the BIOS has stored, or `None` if this laptop can't do it.
    pub(crate) fn stored_mv(&self) -> Option<i32> {
        std::fs::read_to_string(&self.path)
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// Store an offset for the next boot. Takes the BIOS over 100 ms, so it runs
    /// off the async threads.
    pub(crate) async fn store(&self, mv: i32) -> Result<(), String> {
        if !(MIN_MV..=0).contains(&mv) {
            return Err(format!("{mv} mV is outside {MIN_MV} to 0 mV"));
        }
        let bios = self.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::write(&bios.path, mv.to_string())
                .map_err(|e| format!("the BIOS refused the voltage offset: {e}"))?;
            match bios.stored_mv() {
                Some(now) if now == mv => Ok(()),
                now => Err(format!(
                    "the BIOS did not keep the voltage offset (wanted {mv}, reads {now:?})"
                )),
            }
        })
        .await
        .map_err(|e| format!("could not store the voltage offset: {e}"))?
    }
}

/// Whether the stored offset is not the one the CPU is running with.
pub(crate) fn reboot_pending(stored_mv: i32, live_mv: Option<f64>) -> bool {
    live_mv.is_some_and(|live| (live - f64::from(stored_mv)).abs() > 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bios_with(name: &str, content: &str) -> (PathBuf, BiosUndervolt) {
        let path = std::env::temp_dir().join(format!("omen-bios-uv-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        (path.clone(), BiosUndervolt::at(&path))
    }

    #[test]
    fn no_driver_attribute_means_unsupported() {
        let bios = BiosUndervolt::at(Path::new("/nonexistent/cpu_core_voltage_offset_mv"));
        assert_eq!(bios.stored_mv(), None);
    }

    #[test]
    fn stored_offset_is_read_from_the_driver() {
        let (path, bios) = bios_with("read", "-130\n");
        assert_eq!(bios.stored_mv(), Some(-130));
        std::fs::write(&path, "garbage\n").unwrap();
        assert_eq!(bios.stored_mv(), None);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn storing_an_offset_replaces_the_old_one() {
        let (path, bios) = bios_with("store", "-130\n");
        assert_eq!(bios.store(-125).await, Ok(()));
        assert_eq!(bios.stored_mv(), Some(-125));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn unsafe_offsets_never_reach_the_bios() {
        let (path, bios) = bios_with("range", "-130\n");
        for mv in [1, 25, MIN_MV - 1, i32::MIN, i32::MAX] {
            assert!(bios.store(mv).await.is_err(), "{mv} mV must be refused");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "-130\n");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn an_offset_the_bios_did_not_keep_is_an_error() {
        // Accepts the write, but reads back nothing.
        let bios = BiosUndervolt::at(Path::new("/dev/null"));
        assert!(bios.store(-125).await.is_err());
    }

    #[tokio::test]
    async fn a_slow_bios_does_not_block_the_daemon() {
        // The real BIOS takes over 100 ms. A pipe that nobody reads yet blocks
        // the write the same way.
        let path = std::env::temp_dir().join(format!("omen-bios-uv-{}-slow", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        let pipe = path.clone();
        let slow_bios = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let stored = std::fs::read_to_string(&pipe).unwrap();
            std::fs::write(&pipe, stored).unwrap();
        });

        let bios = BiosUndervolt::at(&path);
        let store = bios.store(-125);
        tokio::pin!(store);
        let mut other_work = 0;
        let result = loop {
            tokio::select! {
                result = &mut store => break result,
                _ = tokio::time::sleep(std::time::Duration::from_millis(5)) => other_work += 1,
            }
        };
        slow_bios.join().unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(result, Ok(()));
        assert!(other_work > 3, "nothing else ran while the BIOS was busy");
    }

    #[test]
    fn reboot_is_pending_until_the_cpu_runs_the_stored_offset() {
        assert!(reboot_pending(-125, Some(-129.8828125)));
        assert!(!reboot_pending(-125, Some(-125.0)));
        // The register counts in 1/1.024 mV, so -130 reads back as -129.88.
        assert!(!reboot_pending(-130, Some(-129.8828125)));
        assert!(reboot_pending(0, Some(-129.8828125)));
        assert!(!reboot_pending(-125, None), "live value unknown");
    }
}
