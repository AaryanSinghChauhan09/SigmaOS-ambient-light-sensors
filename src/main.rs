#![forbid(unsafe_code)]
//! SigmaOS-ambient-light-sensors — IIO ALS reader CLI.
//!
//! Commands:
//!   list              List all discovered light channels
//!   lux               Brightest calibrated illuminance (lux)
//!   watch [INTERVAL]  Continuously print lux readings
//!
//! Reads /sys/bus/iio/devices (SIGMAOS_SYSFS_ROOT override).

use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use ambient_light_sensors::{AmbientLight, ChannelKind};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-ambient-light-sensors: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-ambient-light-sensors <command>\n\
         \n\
         commands:\n\
         \x20 list\n\
         \x20 lux\n\
         \x20 watch [INTERVAL_SECONDS]";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }
    let als = AmbientLight::new();
    match args[0].as_str() {
        "list" => match als.channels() {
            Ok(chs) => {
                for c in chs {
                    let unit = match c.kind {
                        ChannelKind::Illuminance => "lux",
                        ChannelKind::Intensity => "raw",
                    };
                    println!(
                        "{} {} {} raw={} scale={} offset={} -> {:.4} {}",
                        c.device,
                        c.sensor_name,
                        match c.kind {
                            ChannelKind::Illuminance => "illuminance",
                            ChannelKind::Intensity => "intensity",
                        },
                        c.raw,
                        c.scale,
                        c.offset,
                        c.value(),
                        unit
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "lux" => match als.brightest_lux() {
            Ok(Some(lux)) => {
                println!("{lux:.2}");
                ExitCode::SUCCESS
            }
            Ok(None) => {
                println!("(no calibrated ALS found)");
                ExitCode::from(1)
            }
            Err(e) => fail(e),
        },
        "watch" => {
            let interval = args
                .get(1)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1)
                .max(1);
            loop {
                match als.brightest_lux() {
                    Ok(Some(lux)) => println!("{lux:.2}"),
                    Ok(None) => println!("(no ALS)"),
                    Err(e) => {
                        eprintln!("sigmaos-ambient-light-sensors: {e}");
                    }
                }
                sleep(Duration::from_secs(interval));
            }
        }
        _ => usage(),
    }
}
