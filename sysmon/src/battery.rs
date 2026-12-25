//! Battery level from /sys/class/power_supply: every system battery combined, by energy.

use std::{collections::HashMap, fs, path::Path};

/// One power supply's `uevent` file as `POWER_SUPPLY_*` key (prefix stripped) → value.
type Supply = HashMap<String, String>;

fn parse_uevent(s: &str) -> Supply {
    s.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((
                k.trim().trim_start_matches("POWER_SUPPLY_").to_string(),
                v.trim().to_string(),
            ))
        })
        .collect()
}

/// Combined charge percentage and whether the machine is charging (or full / held at a charge
/// limit on AC), over every
/// system battery. `None` when there is none.
pub fn read_battery() -> Option<(u8, bool)> {
    let root = Path::new("/sys/class/power_supply");
    let mut names: Vec<_> = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.file_name())
        .collect();
    names.sort();
    let supplies: Vec<Supply> = names
        .iter()
        .filter_map(|n| {
            let dir = root.join(n);
            let mut s = parse_uevent(&fs::read_to_string(dir.join("uevent")).ok()?);
            // Older kernels leave TYPE / SCOPE out of uevent; the attribute files have them.
            for key in ["TYPE", "SCOPE"] {
                if !s.contains_key(key) {
                    if let Ok(v) = fs::read_to_string(dir.join(key.to_ascii_lowercase())) {
                        s.insert(key.to_string(), v.trim().to_string());
                    }
                }
            }
            Some(s)
        })
        .collect();
    combine(&supplies)
}

/// Energy now/full in µWh: from ENERGY_*, or CHARGE_* (µAh) times the design voltage.
fn energy(s: &Supply) -> Option<(f64, f64)> {
    let num = |k: &str| s.get(k)?.parse::<f64>().ok();
    if let (Some(now), Some(full)) = (num("ENERGY_NOW"), num("ENERGY_FULL")) {
        return (full > 0.0).then_some((now, full));
    }
    let (now, full) = (num("CHARGE_NOW")?, num("CHARGE_FULL")?);
    let volts = num("VOLTAGE_MIN_DESIGN")
        .or_else(|| num("VOLTAGE_NOW"))
        .filter(|v| *v > 0.0)?
        / 1_000_000.0;
    (full > 0.0).then_some((now * volts, full * volts))
}

fn combine(supplies: &[Supply]) -> Option<(u8, bool)> {
    let bats: Vec<&Supply> = supplies
        .iter()
        .filter(|s| s.get("TYPE").map(String::as_str) == Some("Battery"))
        // Mice, keyboards and headsets report their batteries with scope Device.
        .filter(|s| s.get("SCOPE").map(String::as_str) != Some("Device"))
        .filter(|s| s.get("PRESENT").map(String::as_str) != Some("0"))
        .collect();
    if bats.is_empty() {
        return None;
    }
    let capacity = |s: &Supply| s.get("CAPACITY")?.parse::<f64>().ok();
    let pct = if bats.len() == 1 {
        capacity(bats[0]).or_else(|| energy(bats[0]).map(|(n, f)| n / f * 100.0))?
    } else {
        // Weighted by size: a full small battery and an empty big one are not 50 %.
        let energies: Option<Vec<(f64, f64)>> = bats.iter().map(|s| energy(s)).collect();
        match energies {
            Some(e) => {
                let (now, full) = e
                    .iter()
                    .fold((0.0, 0.0), |(n, f), (bn, bf)| (n + bn, f + bf));
                now / full * 100.0
            }
            None => {
                let caps: Vec<f64> = bats.iter().filter_map(|s| capacity(s)).collect();
                if caps.is_empty() {
                    return None;
                }
                caps.iter().sum::<f64>() / caps.len() as f64
            }
        }
    };
    fn status(s: &Supply) -> &str {
        s.get("STATUS").map(String::as_str).unwrap_or("")
    }
    // "Not charging" is on external power but held below full (a charge limit, or an idle
    // second battery); it counts as plugged in like "Full", matching UPower's "pending charge".
    let charging = bats.iter().any(|s| status(s) == "Charging")
        || bats
            .iter()
            .all(|s| matches!(status(s), "Full" | "Not charging"));
    Some((pct.round().clamp(0.0, 100.0) as u8, charging))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supplies(fixtures: &[&str]) -> Vec<Supply> {
        fixtures.iter().map(|f| parse_uevent(f)).collect()
    }

    const AC: &str = "POWER_SUPPLY_NAME=AC\nPOWER_SUPPLY_TYPE=Mains\nPOWER_SUPPLY_ONLINE=0\n";

    #[test]
    fn single_battery_uses_capacity() {
        let s = supplies(&[
            AC,
            "POWER_SUPPLY_NAME=BAT0\nPOWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Discharging\n\
             POWER_SUPPLY_PRESENT=1\nPOWER_SUPPLY_ENERGY_NOW=30000000\n\
             POWER_SUPPLY_ENERGY_FULL=60000000\nPOWER_SUPPLY_CAPACITY=51\n",
        ]);
        assert_eq!(combine(&s), Some((51, false)));
    }

    #[test]
    fn two_batteries_combine_by_energy() {
        // ThinkPad-style: a small internal battery that is full and a big one nearly empty,
        // the big one being drained first. The old reader showed BAT0's "100 %, charging".
        let s = supplies(&[
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Full\nPOWER_SUPPLY_ENERGY_NOW=24000000\n\
             POWER_SUPPLY_ENERGY_FULL=24000000\nPOWER_SUPPLY_CAPACITY=100\n",
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Discharging\n\
             POWER_SUPPLY_ENERGY_NOW=8000000\nPOWER_SUPPLY_ENERGY_FULL=72000000\n\
             POWER_SUPPLY_CAPACITY=11\n",
        ]);
        assert_eq!(combine(&s), Some((33, false)));
    }

    #[test]
    fn charge_units_convert_through_voltage() {
        // One battery reports energy (µWh), the other charge (µAh): 3 Ah × 11.1 V = 33.3 Wh.
        let s = supplies(&[
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Charging\n\
             POWER_SUPPLY_ENERGY_NOW=0\nPOWER_SUPPLY_ENERGY_FULL=33300000\n",
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Charging\n\
             POWER_SUPPLY_CHARGE_NOW=3000000\nPOWER_SUPPLY_CHARGE_FULL=3000000\n\
             POWER_SUPPLY_VOLTAGE_MIN_DESIGN=11100000\n",
        ]);
        assert_eq!(combine(&s), Some((50, true)));
    }

    #[test]
    fn device_batteries_and_odd_names_are_handled() {
        // A battery not called BAT0/BAT1 counts; a wireless mouse's battery does not.
        let s = supplies(&[
            "POWER_SUPPLY_NAME=hidpp_battery_0\nPOWER_SUPPLY_TYPE=Battery\n\
             POWER_SUPPLY_SCOPE=Device\nPOWER_SUPPLY_CAPACITY=5\n\
             POWER_SUPPLY_STATUS=Discharging\n",
            "POWER_SUPPLY_NAME=CMB0\nPOWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_CAPACITY=80\n\
             POWER_SUPPLY_STATUS=Full\n",
        ]);
        assert_eq!(combine(&s), Some((80, true)));
        assert_eq!(combine(&supplies(&[AC])), None);
        assert_eq!(
            combine(&supplies(&[
                "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_SCOPE=Device\nPOWER_SUPPLY_CAPACITY=5\n"
            ])),
            None
        );
    }

    #[test]
    fn mixed_units_without_voltage_average_capacity() {
        let s = supplies(&[
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_ENERGY_NOW=1\nPOWER_SUPPLY_ENERGY_FULL=2\n\
             POWER_SUPPLY_CAPACITY=50\nPOWER_SUPPLY_STATUS=Discharging\n",
            "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_CHARGE_NOW=9\nPOWER_SUPPLY_CHARGE_FULL=10\n\
             POWER_SUPPLY_CAPACITY=90\nPOWER_SUPPLY_STATUS=Not charging\n",
        ]);
        assert_eq!(combine(&s), Some((70, false)));
    }

    #[test]
    fn charge_limit_counts_as_plugged_in() {
        // Plugged in, held at an 80 % charge limit: the kernel reports "Not charging".
        let limited = "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Not charging\n\
                       POWER_SUPPLY_CAPACITY=80\n";
        assert_eq!(combine(&supplies(&[limited])), Some((80, true)));
        // Two batteries on AC, one full and one held at its limit.
        let full = "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Full\n\
                    POWER_SUPPLY_ENERGY_NOW=24000000\nPOWER_SUPPLY_ENERGY_FULL=24000000\n";
        let idle = "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Not charging\n\
                    POWER_SUPPLY_ENERGY_NOW=48000000\nPOWER_SUPPLY_ENERGY_FULL=72000000\n";
        assert_eq!(combine(&supplies(&[full, idle])), Some((75, true)));
    }
}
