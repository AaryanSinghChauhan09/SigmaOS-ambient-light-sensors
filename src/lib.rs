#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-ambient-light-sensors: real IIO ambient light sensor reader.
//!
//! Scans `<root>/sys/bus/iio/devices/iio:device*` (`SIGMAOS_SYSFS_ROOT`
//! override, default `/`) for `in_illuminance_*` channels and computes
//! lux from `in_illuminance_input_raw * scale + offset` — the same
//! math libiio exposes. Also reports `in_intensity` (raw light
//! intensity) for sensors without a calibrated lux channel.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum SensorError {
    Io(std::io::Error),
    Parse { what: String, text: String },
}

impl fmt::Display for SensorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Parse { what, text } => write!(f, "cannot parse {what}: {text:?}"),
        }
    }
}

impl std::error::Error for SensorError {}

impl From<std::io::Error> for SensorError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// One IIO light-sensing channel.
#[derive(Debug, Clone, PartialEq)]
pub struct LightChannel {
    /// IIO device name (`iio:device0`).
    pub device: String,
    /// `name` file content if present (e.g. `ams_tcs3416`).
    pub sensor_name: String,
    /// Channel kind: `illuminance` (lux) or `intensity` (raw).
    pub kind: ChannelKind,
    /// Raw ADC value.
    pub raw: i64,
    /// Scale factor (default 1.0).
    pub scale: f64,
    /// Offset (default 0.0).
    pub offset: f64,
}

/// Channel classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChannelKind {
    /// `in_illuminance_input` — calibrated to lux.
    Illuminance,
    /// `in_intensity` or other light channel — arbitrary units.
    Intensity,
}

impl LightChannel {
    /// Physical value: `raw * scale + offset`.
    pub fn value(&self) -> f64 {
        self.raw as f64 * self.scale + self.offset
    }

    /// Lux value if this is a calibrated illuminance channel.
    pub fn lux(&self) -> Option<f64> {
        match self.kind {
            ChannelKind::Illuminance => Some(self.value()),
            ChannelKind::Intensity => None,
        }
    }
}

/// Read a numeric sysfs attribute, returning None when absent.
fn read_num(path: &Path) -> Option<f64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
}

fn read_i64(path: &Path) -> Option<i64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
}

/// Discover all IIO light channels under `root`.
pub fn scan(root: &Path) -> Result<Vec<LightChannel>, SensorError> {
    let devices_dir = root.join("sys/bus/iio/devices");
    let entries = match std::fs::read_dir(&devices_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for ent in entries.flatten() {
        let dev_path = ent.path();
        let dev_name = ent.file_name().to_string_lossy().into_owned();
        if !dev_name.starts_with("iio:device") {
            continue;
        }
        let sensor_name = std::fs::read_to_string(dev_path.join("name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        // Channel families: in_illuminance_input, in_intensity_input,
        // plus *_illuminance (e.g. in_illuminance_raw on some drivers
        // is still the input; also support in_illuminance_mean etc. —
        // we take the first *_input file found per family).
        for (prefix, kind) in [
            ("in_illuminance_input", ChannelKind::Illuminance),
            ("in_intensity_input", ChannelKind::Intensity),
        ] {
            let raw_path = dev_path.join(format!("{prefix}_raw"));
            let Some(raw) = read_i64(&raw_path) else {
                continue;
            };
            out.push(LightChannel {
                device: dev_name.clone(),
                sensor_name: sensor_name.clone(),
                kind,
                raw,
                scale: read_num(&dev_path.join(format!("{prefix}_scale"))).unwrap_or(1.0),
                offset: read_num(&dev_path.join(format!("{prefix}_offset"))).unwrap_or(0.0),
            });
        }
    }
    out.sort_by(|a, b| a.device.cmp(&b.device).then(a.kind.cmp(&b.kind)));
    Ok(out)
}

/// Ambient light sensor backend.
pub struct AmbientLight {
    root: PathBuf,
}

impl AmbientLight {
    pub fn new() -> Self {
        Self {
            root: std::env::var_os("SIGMAOS_SYSFS_ROOT")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/")),
        }
    }

    /// All discovered light channels.
    pub fn channels(&self) -> Result<Vec<LightChannel>, SensorError> {
        scan(&self.root)
    }

    /// Brightest calibrated illuminance reading in lux.
    pub fn brightest_lux(&self) -> Result<Option<f64>, SensorError> {
        Ok(self
            .channels()?
            .iter()
            .filter_map(|c| c.lux())
            .reduce(f64::max))
    }
}

impl Default for AmbientLight {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_iio(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("sigmaos-als-{}-{}", tag, std::process::id()));
        let dev = base.join("sys/bus/iio/devices/iio:device0");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("name"), "test_als\n").unwrap();
        std::fs::write(dev.join("in_illuminance_input_raw"), "1234\n").unwrap();
        std::fs::write(dev.join("in_illuminance_input_scale"), "0.001\n").unwrap();
        std::fs::write(dev.join("in_illuminance_input_offset"), "-5\n").unwrap();
        base
    }

    #[test]
    fn test_scan_illuminance() {
        let root = fake_iio("scan");
        let ch = scan(&root).unwrap();
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].kind, ChannelKind::Illuminance);
        assert_eq!(ch[0].sensor_name, "test_als");
        // 1234 * 0.001 - 5 = -3.766 lux
        assert!((ch[0].lux().unwrap() - (-3.766)).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_scan_empty() {
        let dir = std::env::temp_dir().join(format!("sigmaos-als-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(scan(&dir).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_intensity_channel() {
        let base = std::env::temp_dir().join(format!("sigmaos-als-int-{}", std::process::id()));
        let dev = base.join("sys/bus/iio/devices/iio:device1");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("in_intensity_input_raw"), "42\n").unwrap();
        let ch = scan(&base).unwrap();
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].kind, ChannelKind::Intensity);
        assert_eq!(ch[0].lux(), None);
        assert_eq!(ch[0].value(), 42.0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
