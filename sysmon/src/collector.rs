//! sysinfo-backed collector; call `refresh` from a 1 s timer.

use std::{collections::VecDeque, time::Instant};

use sysinfo::{Components, Disks, Networks, ProcessesToUpdate, System};

use crate::{
    battery::read_battery,
    gpu::{GpuCollector, GpuInfo},
};

#[derive(Clone, Debug, Default)]
pub struct SysSnapshot {
    pub cpu_usage: Vec<f32>,
    pub cpu_freq_mhz: u64,
    pub cpu_model: String,
    pub cpu_total: f32,
    pub cpu_temp_c: Option<f32>,
    pub load_avg: [f32; 3],
    pub uptime_secs: u64,
    pub kernel: String,
    pub hostname: String,
    pub ram_used_kb: u64,
    pub ram_total_kb: u64,
    /// Reclaimable (page cache, buffers): neither used nor free.
    pub ram_cached_kb: u64,
    pub gpus: Vec<GpuInfo>,
    /// Every temperature sensor: (label, °C), hottest first.
    pub temps: Vec<(String, f32)>,
    pub swap_used_kb: u64,
    pub swap_total_kb: u64,
    pub net_tx_kbps: f32,
    pub net_rx_kbps: f32,
    pub net_tx_history: Vec<f32>,
    pub net_rx_history: Vec<f32>,
    pub net_iface: String,
    pub net_ip: String,
    pub disks: Vec<DiskInfo>,
    pub processes: Vec<ProcInfo>,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    /// Where the drive's main filesystem is mounted; empty when nothing on it is mounted.
    pub mount: String,
    /// Kernel name of the physical drive ("nvme1n1"), when known.
    pub device: String,
    /// Drive model ("KINGSTON SKC3000D2048G"), when the kernel reports it.
    pub model: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub fs_type: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_kb: u64,
}

pub struct SysmonCollector {
    system: System,
    networks: Networks,
    disks: Disks,
    components: Components,
    last_refresh: Instant,
    tx_history: VecDeque<f32>,
    rx_history: VecDeque<f32>,
    history_len: usize,
    snapshot: SysSnapshot,
    ticks: u64,
    gpu: GpuCollector,
    gpus: Vec<GpuInfo>,
}

impl SysmonCollector {
    pub fn new() -> Self {
        let mut collector = Self {
            system: System::new_all(),
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            components: Components::new_with_refreshed_list(),
            last_refresh: Instant::now(),
            tx_history: VecDeque::new(),
            rx_history: VecDeque::new(),
            history_len: 60,
            snapshot: SysSnapshot::default(),
            ticks: 0,
            gpu: GpuCollector::new(),
            gpus: Vec::new(),
        };
        collector.refresh();
        collector
    }

    /// Refresh everything that changes quickly. Slow lists (disks, components) refresh
    /// every 10th call.
    pub fn refresh(&mut self) {
        let now = Instant::now();
        let elapsed = now
            .duration_since(self.last_refresh)
            .as_secs_f32()
            .max(0.05);
        self.last_refresh = now;
        self.ticks += 1;

        self.system.refresh_cpu_all();
        self.system.refresh_memory();
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        self.networks.refresh(true);
        if self.ticks % 10 == 1 {
            self.disks.refresh(true);
        }
        if self.ticks % 2 == 1 {
            self.components.refresh(true);
            // nvidia-smi is a process spawn: every other second is plenty.
            self.gpus = self.gpu.sample();
        }

        let cpu_usage: Vec<f32> = self.system.cpus().iter().map(|c| c.cpu_usage()).collect();
        let cpu_total = if cpu_usage.is_empty() {
            0.0
        } else {
            cpu_usage.iter().sum::<f32>() / cpu_usage.len() as f32
        };
        let cpu_freq_mhz = self
            .system
            .cpus()
            .iter()
            .map(|c| c.frequency())
            .max()
            .unwrap_or(0);
        let cpu_model = self
            .system
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .unwrap_or_else(|| "Unknown CPU".into());
        let cpu_temp_c = self
            .components
            .iter()
            .filter(|c| {
                let l = c.label().to_ascii_lowercase();
                l.contains("package")
                    || l.contains("tctl")
                    || l.contains("cpu")
                    || l.contains("core 0")
            })
            .filter_map(|c| c.temperature())
            .fold(None, |acc: Option<f32>, t| {
                Some(acc.map_or(t, |a| a.max(t)))
            });

        // sysinfo reports bytes since the previous refresh; convert to kB/s. Loopback traffic
        // never leaves the machine and is not network activity.
        let tx_bytes: u64 = self
            .networks
            .iter()
            .filter(|(name, _)| counts_as_network(name))
            .map(|(_, n)| n.transmitted())
            .sum();
        let rx_bytes: u64 = self
            .networks
            .iter()
            .filter(|(name, _)| counts_as_network(name))
            .map(|(_, n)| n.received())
            .sum();
        let net_tx_kbps = tx_bytes as f32 / 1024.0 / elapsed;
        let net_rx_kbps = rx_bytes as f32 / 1024.0 / elapsed;
        push_history(&mut self.tx_history, net_tx_kbps, self.history_len);
        push_history(&mut self.rx_history, net_rx_kbps, self.history_len);

        let (net_iface, net_ip) = primary_interface(&self.networks);

        let mounted: Vec<(String, DiskInfo)> = self
            .disks
            .list()
            .iter()
            .filter(|d| shows_mount(&d.mount_point().to_string_lossy()) && d.total_space() > 0)
            .map(|d| {
                (
                    d.name().to_string_lossy().to_string(),
                    DiskInfo {
                        mount: d.mount_point().display().to_string(),
                        device: String::new(),
                        model: String::new(),
                        used_bytes: d.total_space().saturating_sub(d.available_space()),
                        total_bytes: d.total_space(),
                        fs_type: d.file_system().to_string_lossy().to_string(),
                    },
                )
            })
            .collect();
        let disks = physical_disks(mounted);
        let mut processes: Vec<ProcInfo> = self
            .system
            .processes()
            .iter()
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| ProcInfo {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().to_string(),
                cpu_pct: p.cpu_usage(),
                mem_kb: p.memory() / 1024,
            })
            .collect();
        processes.sort_by(|a, b| {
            b.cpu_pct
                .partial_cmp(&a.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.mem_kb.cmp(&a.mem_kb))
        });
        processes.truncate(12);

        let mut temps: Vec<(String, f32)> = self
            .components
            .iter()
            .filter_map(|c| Some((short_sensor_label(c.label())?, c.temperature()?)))
            .filter(|(_, t)| *t > 0.0 && *t < 150.0)
            .collect();
        hottest_per_label(&mut temps);

        let battery = read_battery();
        let load = System::load_average();
        self.snapshot = SysSnapshot {
            cpu_usage,
            cpu_freq_mhz,
            cpu_model,
            cpu_total,
            cpu_temp_c,
            load_avg: [load.one as f32, load.five as f32, load.fifteen as f32],
            uptime_secs: System::uptime(),
            kernel: format!(
                "{} {}",
                System::name().unwrap_or_else(|| "Linux".into()),
                System::kernel_version().unwrap_or_default()
            ),
            hostname: System::host_name().unwrap_or_else(|| "edex".into()),
            ram_used_kb: self.system.used_memory() / 1024,
            ram_total_kb: self.system.total_memory() / 1024,
            ram_cached_kb: self
                .system
                .available_memory()
                .saturating_sub(self.system.free_memory())
                / 1024,
            gpus: self.gpus.clone(),
            temps,
            swap_used_kb: self.system.used_swap() / 1024,
            swap_total_kb: self.system.total_swap() / 1024,
            net_tx_kbps,
            net_rx_kbps,
            net_tx_history: self.tx_history.iter().copied().collect(),
            net_rx_history: self.rx_history.iter().copied().collect(),
            net_iface,
            net_ip,
            disks,
            processes,
            battery_pct: battery.map(|(p, _)| p),
            battery_charging: battery.map(|(_, c)| c).unwrap_or(false),
        };
    }

    pub fn snapshot(&self) -> &SysSnapshot {
        &self.snapshot
    }

    /// Whether a process with the given name is running (used by privacy probes).
    pub fn process_running(&self, name: &str) -> bool {
        self.system
            .processes()
            .values()
            .any(|p| p.name().to_string_lossy() == name)
    }
}

impl Default for SysmonCollector {
    fn default() -> Self {
        Self::new()
    }
}

/// "amdgpu edge" → "GPU edge", "k10temp Tctl" → "CPU Tctl", "nvme Composite KINGSTON …" →
/// "NVMe KINGSTON". `None` for sensors not worth showing: an NVMe drive's extra "Sensor 1/2"
/// read the controller, which runs hot by design (80 °C+) and alarmed for nothing; the drive's
/// Composite temperature is the one its health thresholds refer to.
fn short_sensor_label(label: &str) -> Option<String> {
    let mut words = label.split_whitespace();
    let chip = words.next().unwrap_or("").to_ascii_lowercase();
    let rest: Vec<&str> = words.collect();
    let kind = match chip.as_str() {
        "k10temp" | "coretemp" | "zenpower" | "cpu_thermal" | "x86_pkg_temp" => "CPU",
        "amdgpu" | "nouveau" | "radeon" | "i915" | "xe" => "GPU",
        c if c.starts_with("nvme") => "NVMe",
        "acpitz" => "ACPI",
        "iwlwifi_1" | "iwlwifi" | "mt7921_phy0" => "WiFi",
        _ => "",
    };
    let rest = rest.join(" ");
    let rest = rest.trim_start_matches("Package id 0").trim();
    if kind == "NVMe" {
        if rest.starts_with("Sensor") {
            return None;
        }
        // "Composite KINGSTON SKC3000D2048G" → "NVMe KINGSTON"
        let model = rest
            .trim_start_matches("Composite")
            .split_whitespace()
            .next();
        return Some(match model {
            Some(m) => format!("NVMe {m}"),
            None => "NVMe".to_string(),
        });
    }
    Some(match (kind, rest) {
        ("", _) => label.to_string(),
        (_, "") => kind.to_string(),
        (k, r) => format!("{k} {r}"),
    })
}

/// One row per physical drive: its main mounted filesystem (btrfs subvolumes and other
/// mounts of the same filesystem collapse into the shortest mount point), or the drive's size
/// when nothing on it is mounted. Mounted filesystems on no known drive (network, LVM) follow.
fn physical_disks(mounted: Vec<(String, DiskInfo)>) -> Vec<DiskInfo> {
    let sys = std::path::Path::new("/sys/block");
    let mut drives: Vec<String> = std::fs::read_dir(sys)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| {
                    !["loop", "ram", "zram", "sr", "dm-", "md", "fd", "nbd"]
                        .iter()
                        .any(|p| n.starts_with(p))
                })
                .collect()
        })
        .unwrap_or_default();
    drives.sort();
    let mut used = vec![false; mounted.len()];
    let mut out = Vec::new();
    for drive in &drives {
        let size = std::fs::read_to_string(sys.join(drive).join("size"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
            * 512;
        if size == 0 {
            continue;
        }
        let model = std::fs::read_to_string(sys.join(drive).join("device/model"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        // The biggest filesystem on this drive, shown at its shortest mount point.
        let mut best: Option<DiskInfo> = None;
        for (i, (dev, info)) in mounted.iter().enumerate() {
            if drive_of(dev).as_deref() != Some(drive.as_str()) {
                continue;
            }
            used[i] = true;
            let better = match &best {
                None => true,
                Some(b) => {
                    info.total_bytes > b.total_bytes
                        || (info.total_bytes == b.total_bytes && info.mount.len() < b.mount.len())
                }
            };
            if better {
                best = Some(info.clone());
            }
        }
        out.push(match best {
            Some(mut d) => {
                d.device = drive.clone();
                d.model = model;
                d
            }
            None => DiskInfo {
                mount: String::new(),
                device: drive.clone(),
                model,
                used_bytes: 0,
                total_bytes: size,
                fs_type: String::new(),
            },
        });
    }
    // Mounted elsewhere (network shares, LVM without a resolvable drive): one row per filesystem.
    let mut rest: Vec<DiskInfo> = mounted
        .into_iter()
        .zip(used)
        .filter(|(_, u)| !u)
        .map(|((_, d), _)| d)
        .collect();
    rest.sort_by(|a, b| {
        a.mount
            .len()
            .cmp(&b.mount.len())
            .then_with(|| a.mount.cmp(&b.mount))
    });
    rest.dedup_by(|a, b| {
        a.total_bytes == b.total_bytes && a.used_bytes == b.used_bytes && a.fs_type == b.fs_type
    });
    // The drive holding / first.
    out.sort_by_key(|d| (d.mount != "/", d.mount.is_empty()));
    out.extend(rest);
    out
}

/// The physical drive under block device `dev` ("/dev/nvme0n1p2" → "nvme0n1"; device-mapper
/// devices resolve through their slaves).
fn drive_of(dev: &str) -> Option<String> {
    let name = dev.rsplit('/').next()?;
    let mut name = name.to_string();
    if dev.starts_with("/dev/mapper/") {
        // /dev/mapper/foo → dm-N
        let target = std::fs::read_link(dev).ok()?;
        name = target.file_name()?.to_string_lossy().to_string();
    }
    for _ in 0..4 {
        if std::path::Path::new("/sys/block")
            .join(&name)
            .join("device")
            .exists()
        {
            return Some(name);
        }
        let class = std::path::Path::new("/sys/class/block").join(&name);
        if name.starts_with("dm-") {
            let slave = std::fs::read_dir(class.join("slaves"))
                .ok()?
                .flatten()
                .next()?
                .file_name()
                .to_string_lossy()
                .to_string();
            name = slave;
            continue;
        }
        // A partition: its sysfs directory sits inside the drive's.
        let real = std::fs::canonicalize(&class).ok()?;
        let parent = real.parent()?.file_name()?.to_string_lossy().to_string();
        if parent == "block" {
            return None;
        }
        name = parent;
    }
    None
}

/// Sort sensors hottest first and keep one reading per label (the hottest). `dedup_by` alone
/// only drops adjacent duplicates, so two same-label sensors with another reading between them
/// both stayed.
fn hottest_per_label(temps: &mut Vec<(String, f32)>) {
    temps.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut seen = std::collections::HashSet::new();
    temps.retain(|(label, _)| seen.insert(label.clone()));
}

/// Whether a mounted filesystem gets its own row: not the EFI partition under /boot, runtime
/// mounts under /run or snap images. Removable drives that udisks mounts under /run/media do.
fn shows_mount(mp: &str) -> bool {
    !(mp.starts_with("/boot") && mp.len() > 5)
        && !(mp.starts_with("/run") && !mp.starts_with("/run/media/"))
        && !mp.starts_with("/snap")
}

/// Whether an interface's traffic counts toward the network rate (not loopback).
fn counts_as_network(name: &str) -> bool {
    name != "lo"
}

fn push_history(history: &mut VecDeque<f32>, value: f32, max_len: usize) {
    history.push_back(value);
    while history.len() > max_len {
        history.pop_front();
    }
}

/// Interface carrying the default route and its first IPv4 address.
fn primary_interface(networks: &Networks) -> (String, String) {
    let iface = default_route_interface().unwrap_or_default();
    if iface.is_empty() {
        return (String::new(), String::new());
    }
    let ip = networks
        .get(&iface)
        .and_then(|n| {
            n.ip_networks()
                .iter()
                .find(|ip| ip.addr.is_ipv4())
                .map(|ip| ip.addr.to_string())
        })
        .unwrap_or_default();
    (iface, ip)
}

fn default_route_interface() -> Option<String> {
    let route = std::fs::read_to_string("/proc/net/route").ok()?;
    route
        .lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            (cols.len() > 3
                && cols[1] == "00000000"
                && u32::from_str_radix(cols[3], 16)
                    .map(|f| f & 2 != 0)
                    .unwrap_or(false))
            .then(|| cols[0].to_string())
        })
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_temperature_per_label_hottest_first() {
        let mut t = vec![
            ("NVMe KINGSTON".to_string(), 41.0),
            ("GPU edge".to_string(), 45.0),
            ("NVMe KINGSTON".to_string(), 50.0),
            ("CPU Tctl".to_string(), 60.0),
        ];
        hottest_per_label(&mut t);
        assert_eq!(
            t,
            vec![
                ("CPU Tctl".to_string(), 60.0),
                ("NVMe KINGSTON".to_string(), 50.0),
                ("GPU edge".to_string(), 45.0),
            ]
        );
    }

    #[test]
    fn removable_drives_under_run_media_are_shown() {
        assert!(shows_mount("/"));
        assert!(shows_mount("/home"));
        assert!(shows_mount("/boot"));
        assert!(shows_mount("/run/media/user/USB STICK"));
        assert!(!shows_mount("/boot/efi"));
        assert!(!shows_mount("/run/user/1000/doc"));
        assert!(!shows_mount("/snap/core/123"));
    }

    #[test]
    fn loopback_is_not_network_traffic() {
        assert!(!counts_as_network("lo"));
        assert!(counts_as_network("wlan0"));
        assert!(counts_as_network("enp5s0"));
    }

    #[test]
    fn snapshot_has_basic_fields() {
        let c = SysmonCollector::new();
        let s = c.snapshot();
        assert!(!s.cpu_usage.is_empty());
        assert!(s.ram_total_kb > 0);
        assert!(!s.kernel.is_empty());
        assert_eq!(s.net_tx_history.len(), 1);
    }
}
