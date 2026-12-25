# OMEN Space GUI (`omen-gui`)

Built with **Rust**, **GTK4**, and **Libadwaita**, `omen-gui` provides a responsive desktop control center without root privileges, using native OS window decorations (`gtk::ApplicationWindow`) and 63 bundled **Remix Icon (Apache-2.0)** symbolic SVGs compiled via GResource for consistent rendering across all Linux distributions and desktop environments.

## Navigation Layout (`main.rs`)

The sidebar is organized into three collapsible categories (**CONTROL**, **MONITORING**, **SYSTEM**) with a compact 56px icon-rail mode and a pinned Settings entry at the bottom:

- **CONTROL**
  1. **Performance** (`performance_control.rs` + `undervolt.rs` + `monitoring::build_telemetry_dock()`): Segmented **General | Undervolt & Power** pill switcher. **General** hosts Eco / Balanced / Performance mode cards with centered animated SVG icons and hover descriptions, compact Fan Auto / Max / Custom / Presets / EC delegate controls, a full-width CPU & GPU curve editor, and an equal-width **CPU | GPU | RAM** telemetry dock pinned at the bottom. **Undervolt & Power** hosts CPU voltage offsets (with 60 s trial confirmation for large offsets; where the BIOS locks the MSR, only a core offset that applies after a reboot, lowered by at most 50 mV at a time), RAPL `PL1`/`PL2`, and TCC ceiling.
  2. **Battery** (`undervolt.rs`): Dedicated live battery status card with 30-day health history chart and **Battery Charge Limiter** (stop/start hysteresis thresholds with `%` units, shutdown hold protection, and one-shot 100% bypass).
  3. **RGB Studio** (`keyboardrgb/` + `desktop_rgb_gui.rs`): Theme-aware (light/dark) interactive keyboard canvas with automatic OS layout detection (`EN / DE / TR-Q / IT / ES`), lightbar, and desktop zone painter + animation presets.
  4. **Macro Keys** (`macro_keys.rs`): Experimental P1–P6 layer editor (`curve-pill` layer switcher, keycap badges, live shortcut/sequence recorder, and streamlined unsupported-hardware report panel).
  5. **MUX Switch** (`mux.rs`): Hardware-gated mode cards (Advanced Optimus & Integrated shown when supported by BIOS), connected display routing, passive D3cold status, and one-click PRIME Offload launch copy.
- **MONITORING**
  6. **System Monitor** (`monitoring/`): Live summary strip (**System Power**, **Power Profile**, **Fan Mode**) with unified CPU & GPU telemetry panels, switchable 60-second **Power / Temp / Load** Cairo area charts, **Memory & Storage**, **Battery & Power**, and firmware metadata.
  7. **Network** (`monitoring/`): Dedicated single-scroll page combining 3-minute network speed/latency telemetry (`WatchNetwork` pinging while visible), Network Booster controls (with `omen-cli game-run` copy), and per-app traffic/limits.
- **SYSTEM**
  8. **Profile Manager** (`appprofiles.rs`): Single-scroll page with global enable toggle, Feral GameMode trigger, defined per-app performance & fan rules (Wayland & X11, header-suffix **Add Profile** action), and window detection mode.
  9. **Security** (`security.rs`, `privacy_ui.rs`, `alerts_ui.rs`): Segmented **Protection | Security status | Change history** pill switcher covering camera/microphone privacy controls, opt-in BadUSB & new TCP listener alerts, read-only posture checks (Secure Boot, MOK signing, TPM, lockdown, CPU mitigations, BIOS/fwupd, LUKS, firewall, Polkit, update source), and clearable change history (`Security.ClearHistory`).
- **Pinned Bottom — Settings Hub (`settings.rs`)**
  - Segmented pill tabs (**General | Updates | Diagnostics**) housing theme pill, language, overlay keycap hotkey recorder, UI scaling, System PM / Battery Eco / Autostart toggles, OTA + `fwupd` firmware updates (`updater/`), and one-click GitHub diagnostic dumps (`debug_center.rs`).

## Interface Scaling & Localization

- **UI Scale (`ui_scale.rs`):** `Ctrl+Shift+Plus` / `Minus` / `0` rescales CSS `px` lengths and `gtk-xft-dpi` cleanly between `80%` and `200%`.
- **Localization (`i18n/`):** Runtime-switchable **English**, **Türkçe**, **Español**, **简体中文**, and **Italiano**. Supports `OMEN_LANG` and `OMEN_INITIAL_PAGE` environment overrides for scripting and screenshots.

## Battery health history

The Battery page shows the first available battery health reading of each UTC day while the GUI is running. The graph covers 30 calendar days. Hover over it for exact readings. Gaps indicate days without a sample. Charge percentage is separate.

The GUI stores only the battery name, UTC days and health percentages in `$XDG_DATA_HOME/omen-space/battery-health.json` (normally `~/.local/share/omen-space/battery-health.json`). A change of battery name starts a new series. If a replacement uses the same name, close the GUI and remove this file to reset the graph.
