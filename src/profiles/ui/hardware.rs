//! Describe the inference host using local OS data. Opening the provider catalogue never loads a model.
use roomkit_tui::protocol::{Choice, PanelDetail, PanelSection, PanelSpec, SettingRole};
use std::sync::OnceLock;

#[derive(Default)]
pub(super) struct Device {
    cpu: Option<String>,
    memory_bytes: Option<u64>,
    graphics: Vec<String>,
}

pub(super) fn device() -> &'static Device {
    static DEVICE: OnceLock<Device> = OnceLock::new();
    DEVICE.get_or_init(|| crate::sync::blocking(detect))
}

impl Device {
    pub(super) fn memory_bytes(&self) -> Option<u64> {
        self.memory_bytes.filter(|&n| n > 0)
    }

    pub(super) fn memory(&self) -> Option<String> {
        let gib = self.memory_bytes()? as f64 / (1u64 << 30) as f64;
        let kind = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "unified memory"
        } else {
            "system RAM"
        };
        Some(format!("{gib:.1} GiB {kind}").replace(".0 GiB", " GiB"))
    }

    pub(super) fn summary(&self) -> String {
        let parts: Vec<_> = [
            self.cpu.as_deref(),
            self.memory().as_deref(),
            self.graphics.first().map(String::as_str),
        ]
        .into_iter()
        .flatten()
        .map(str::to_owned)
        .collect();
        if parts.is_empty() {
            "Hardware details unavailable".into()
        } else {
            parts.join(" · ")
        }
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Device {
    let mut device = Device::default();
    // Read both values in one kernel query. Either may be missing on older machines.
    if let Ok(output) = std::process::Command::new("/usr/sbin/sysctl")
        .args(["machdep.cpu.brand_string", "hw.memsize"])
        .output()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(name) = line.strip_prefix("machdep.cpu.brand_string: ") {
                device.cpu = Some(name.trim().to_owned()).filter(|s| !s.is_empty());
            } else if let Some(size) = line.strip_prefix("hw.memsize: ") {
                device.memory_bytes = size.trim().parse().ok();
            }
        }
    }
    device
}

#[cfg(target_os = "linux")]
fn detect() -> Device {
    use std::fs;
    let cpu = fs::read_to_string("/proc/cpuinfo").ok().and_then(|data| {
        data.lines()
            .filter_map(|l| l.split_once(':'))
            .find_map(|(k, v)| {
                (matches!(k.trim(), "model name" | "Hardware") && !v.trim().is_empty())
                    .then(|| v.trim().to_owned())
            })
    });
    let cpu = cpu
        .or_else(|| {
            fs::read_to_string("/sys/firmware/devicetree/base/model")
                .ok()
                .map(|s| s.trim_end_matches('\0').trim().to_owned())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| Some(std::env::consts::ARCH.to_owned()));
    let physical = fs::read_to_string("/proc/meminfo").ok().and_then(|data| {
        data.lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    });
    let limit = fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|groups| cgroup_limit(std::path::Path::new("/sys/fs/cgroup"), &groups));
    let memory_bytes = physical.into_iter().chain(limit).min();
    let mut graphics = Vec::new();
    for entry in fs::read_dir("/sys/bus/pci/devices")
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if !fs::read_to_string(path.join("class")).is_ok_and(|s| s.starts_with("0x03")) {
            continue;
        }
        let address = entry.file_name();
        let db = fs::read_to_string(format!("/run/udev/data/+pci:{}", address.to_string_lossy()))
            .unwrap_or_default();
        let prop = |key| db.lines().find_map(|line| line.strip_prefix(key));
        let vendor = prop("E:ID_VENDOR_FROM_DATABASE=");
        let model = prop("E:ID_MODEL_FROM_DATABASE=");
        let fallback = |field| {
            fs::read_to_string(path.join(field))
                .ok()
                .map(|s| s.trim().to_owned())
        };
        let pci_name = || {
            Some(format!(
                "PCI display adapter {}:{}",
                fallback("vendor")?,
                fallback("device")?
            ))
        };
        let mut name = match (vendor, model) {
            (Some(vendor), Some(model)) => format!("{vendor} {model}"),
            (_, Some(model)) => model.into(),
            _ => pci_name().unwrap_or_else(|| "PCI display adapter".into()),
        };
        if let Some(bytes) = fallback("mem_info_vram_total")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
        {
            name.push_str(&format!(
                " · {:.1} GiB VRAM",
                bytes as f64 / (1u64 << 30) as f64
            ));
        }
        graphics.push(name);
    }
    graphics.sort();
    Device {
        cpu,
        memory_bytes,
        graphics,
    }
}

#[cfg(target_os = "linux")]
fn cgroup_limit(root: &std::path::Path, groups: &str) -> Option<u64> {
    let group = groups.lines().find_map(|line| line.strip_prefix("0::/"))?;
    let relative = std::path::Path::new(group);
    let mut dir = root.to_owned();
    if relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        dir.push(relative);
    }
    dir.ancestors()
        .take_while(|p| p.starts_with(root))
        .filter_map(|p| {
            std::fs::read_to_string(p.join("memory.max"))
                .ok()?
                .trim()
                .parse()
                .ok()
        })
        .min()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn detect() -> Device {
    Device::default()
}

pub(super) async fn panel() -> PanelSpec {
    let device = device();
    let graphics = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "Integrated Apple GPU, shares memory with the CPU".into()
    } else if device.graphics.is_empty() {
        "Not reported".into()
    } else {
        device.graphics.join("\n")
    };
    let details = vec![
        PanelDetail::new(
            "Processor",
            device.cpu.as_deref().unwrap_or(std::env::consts::ARCH),
        ),
        PanelDetail::new(
            "Memory",
            device.memory().as_deref().unwrap_or("Not reported"),
        ),
        PanelDetail::new("Graphics", graphics),
    ];
    #[cfg(target_os = "linux")]
    let details = {
        let mut details = details;
        if let Some(lines) = nvidia_memory().await
            && !lines.is_empty()
        {
            details.push(PanelDetail::new("Dedicated GPU memory", lines.join("\n")));
        }
        details
    };
    let uzu = match crate::providers::uzu::check_platform() {
        Ok(()) if cfg!(target_os = "linux") => {
            "Uzu on Linux is experimental. It needs a Vulkan 1.3 driver and a dense model: mixture-of-experts models do not run on it yet.".into()
        }
        Ok(()) => "Uzu is enabled in this build. Model support depends on the GPU backend.".into(),
        Err(reason) => reason,
    };
    let sections = vec![
        PanelSection::from_details("This computer", details),
        PanelSection::new(
            "Running local models",
            format!(
                "{uzu} Allow memory for the model weights, conversation context and other applications."
            ),
        ),
    ];
    let report = sections
        .iter()
        .map(|s| s.body.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    PanelSpec::new("device-hardware", "providers", "Device hardware", report)
        .with_sections(sections)
        .with_actions(vec![Choice::new("list", "Back to providers").with_setting(
            "",
            SettingRole::Back,
            "",
        )])
        .with_dismiss("list")
}

// Query dedicated memory on demand. A missing driver or a slow utility cannot hold up setup.
#[cfg(target_os = "linux")]
async fn nvidia_memory() -> Option<Vec<String>> {
    let mut cmd = tokio::process::Command::new("/usr/bin/nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.total",
        "--format=csv,noheader,nounits",
    ])
    .kill_on_drop(true);
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !result.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&result.stdout)
            .lines()
            .filter_map(|l| {
                let (name, mib) = l.rsplit_once(',')?;
                let mib = mib.trim().parse::<u64>().ok()?;
                Some(format!(
                    "{} · {:.1} GiB dedicated VRAM",
                    name.trim(),
                    mib as f64 / 1024.
                ))
            })
            .collect(),
    )
}
