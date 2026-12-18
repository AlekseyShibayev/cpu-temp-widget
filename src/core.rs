// SPDX-License-Identifier: MIT
//! Core logic for Health Widget (no X11 dependencies).

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_VERSION: &str = "1.0.0";
pub const WINDOW_MARGIN_Y: i32 = 4;

pub const THRESHOLD_MIN: f64 = 30.0;
pub const THRESHOLD_MAX: f64 = 115.0;
pub const FONT_SIZE_MIN: i32 = 8;
pub const FONT_SIZE_MAX: i32 = 24;
pub const TEMP_AUTO_MIN: f64 = 20.0;
pub const TEMP_AUTO_MAX: f64 = 120.0;
pub const TEMP_VALID_MIN: f64 = -40.0;
pub const TEMP_VALID_MAX: f64 = 150.0;
pub const MAX_SENSOR_LENGTH: usize = 256;
pub const COORD_MIN: i32 = -100_000;
pub const COORD_MAX: i32 = 100_000;
pub const DEFAULT_SENSOR_RESCAN_INTERVAL: f64 = 5.0;
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
pub const MAX_DESKTOP_BYTES: usize = 16 * 1024;

pub const SENSOR_SENTINELS: [f64; 4] = [0.0, 127.0, 255.0, -127.0];

pub const KNOWN_THERMAL_TYPES: &[&str] = &[
    "x86_pkg_temp",
    "cpu",
    "cpu_thermal",
    "cpu-thermal",
    "soc_thermal",
    "soc-thermal",
    "tcpu",
    "tcpu_pci",
    "acpitz",
    "mtktscpu",
    "mtk_thermal",
    "imx_thermal",
    "rockchip_thermal",
    "rockchip",
    "exynos_tmu",
    "exynos-therm",
    "tegra_thermal",
    "bcm2835_thermal",
    "sun8i_thermal",
    "sun8i-thermal",
    "aml_thermal",
    "amlogic_thermal",
    "qcom_thermal",
];

pub const CPU_HWMON_NAMES: &[&str] = &[
    "coretemp",
    "k10temp",
    "zenpower",
    "thinkpad",
    "cpu_thermal",
    "soc_thermal",
    "soc-thermal",
    "tcpu",
    "tcpu_pci",
    "x86_pkg_temp",
];

pub const CPU_THERMAL_DUPLICATES: &[&str] = &[
    "x86_pkg_temp",
    "cpu",
    "cpu_thermal",
    "cpu-thermal",
    "soc_thermal",
    "soc-thermal",
    "tcpu",
    "tcpu_pci",
    "acpitz",
];

pub const AUTO_PRIORITIES: &[(&str, &str)] = &[
    ("coretemp", "package"),
    ("k10temp", "tccd"),
    ("k10temp", "tdie"),
    ("zenpower", "tdie"),
    ("zenpower", "tccd"),
    ("k10temp", "tctl"),
    ("zenpower", "tctl"),
    ("thinkpad", "cpu"),
    ("thermal", "x86_pkg_temp"),
    ("thermal", "cpu"),
    ("thermal", "soc"),
    ("thermal", "big"),
    ("thermal", "little"),
    ("thermal", "mtktscpu"),
    ("thermal", "imx_thermal"),
    ("thermal", "rockchip"),
    ("thermal", "exynos"),
    ("thermal", "tegra"),
    ("thermal", "bcm2835"),
    ("thermal", "sun8i"),
    ("thermal", "aml"),
    ("thermal", "qcom"),
    ("thermal", "acpitz"),
];

pub const LOAD_THRESHOLD_MIN: f64 = 0.0;
pub const LOAD_THRESHOLD_MAX: f64 = 100.0;
pub const RAM_THRESHOLD_MIN: f64 = 0.0;
pub const RAM_THRESHOLD_MAX: f64 = 1_048_576.0;
pub const DEFAULT_SENSOR: &str = "auto";
pub const DEFAULT_THRESHOLD: f64 = 80.0;
pub const DEFAULT_LOAD_THRESHOLD: f64 = 100.0;
pub const DEFAULT_RAM_THRESHOLD: f64 = 1000.0;
pub const DEFAULT_NORMAL_COLOR: &str = "#ffffff";
pub const DEFAULT_ALERT_COLOR: &str = "#ff6b6b";
pub const DEFAULT_FONT_SIZE: i32 = 12;
pub const CUSTOM_TEXT_MIN: usize = 1;
pub const CUSTOM_TEXT_MAX: usize = 20;
pub const DEFAULT_CUSTOM_TEXT: &str = "-";
pub const LANGUAGE_RU: &str = "ru";
pub const LANGUAGE_EN: &str = "en";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetType {
    Temperature,
    Load,
    Ram,
    Custom,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ArrowStyle {
    Classic,
    Triangle,
    Double,
    Outline,
    Bold,
}

impl ArrowStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            ArrowStyle::Classic => "classic",
            ArrowStyle::Triangle => "triangle",
            ArrowStyle::Double => "double",
            ArrowStyle::Outline => "outline",
            ArrowStyle::Bold => "bold",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "classic" => Some(ArrowStyle::Classic),
            "triangle" => Some(ArrowStyle::Triangle),
            "double" => Some(ArrowStyle::Double),
            "outline" => Some(ArrowStyle::Outline),
            "bold" => Some(ArrowStyle::Bold),
            _ => None,
        }
    }

    pub fn down(self) -> &'static str {
        match self {
            ArrowStyle::Classic => "↓",
            ArrowStyle::Triangle => "▼",
            ArrowStyle::Double => "⇓",
            ArrowStyle::Outline => "⇩",
            ArrowStyle::Bold => "⬇",
        }
    }

    pub fn up(self) -> &'static str {
        match self {
            ArrowStyle::Classic => "↑",
            ArrowStyle::Triangle => "▲",
            ArrowStyle::Double => "⇑",
            ArrowStyle::Outline => "⇧",
            ArrowStyle::Bold => "⬆",
        }
    }

    pub fn pair(self) -> String {
        format!("{} {}", self.down(), self.up())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterfaceKind {
    Wifi,
    Wired,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInterface {
    pub name: String,
    pub kind: InterfaceKind,
    pub active: bool,
}

pub const NETWORK_INTERFACE_MAX_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RamUnit {
    Mb,
    Gb,
}

impl RamUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            RamUnit::Mb => "mb",
            RamUnit::Gb => "gb",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "mb" => Some(RamUnit::Mb),
            "gb" => Some(RamUnit::Gb),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkUnit {
    Mbit,
    Mbyte,
}

impl NetworkUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            NetworkUnit::Mbit => "mbit",
            NetworkUnit::Mbyte => "mbyte",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "mbit" => Some(NetworkUnit::Mbit),
            "mbyte" => Some(NetworkUnit::Mbyte),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NetworkUnit::Mbit => "Mbit/s",
            NetworkUnit::Mbyte => "MB/s",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WidgetConfig {
    #[serde(rename = "type")]
    pub kind: WidgetType,
    pub sensor: String,
    pub threshold: f64,
    pub normal_color: String,
    pub alert_color: String,
    pub alert_enabled: bool,
    pub font_size: i32,
    pub text: String,
    #[serde(rename = "unit")]
    pub ram_unit: RamUnit,
    #[serde(rename = "show_unit")]
    pub ram_show_unit: bool,
    #[serde(rename = "interface")]
    pub network_interface: String,
    pub network_unit: NetworkUnit,
    pub network_show_unit: bool,
    #[serde(rename = "arrows")]
    pub network_arrows: bool,
    #[serde(rename = "arrow_style")]
    pub network_arrow_style: ArrowStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

impl WidgetConfig {
    pub fn temperature_default() -> Self {
        WidgetConfig {
            kind: WidgetType::Temperature,
            sensor: DEFAULT_SENSOR.to_string(),
            threshold: DEFAULT_THRESHOLD,
            normal_color: DEFAULT_NORMAL_COLOR.to_string(),
            alert_color: DEFAULT_ALERT_COLOR.to_string(),
            alert_enabled: true,
            font_size: DEFAULT_FONT_SIZE,
            text: String::new(),
            ram_unit: RamUnit::Mb,
            ram_show_unit: true,
            network_interface: String::new(),
            network_unit: NetworkUnit::Mbit,
            network_show_unit: true,
            network_arrows: true,
            network_arrow_style: ArrowStyle::Classic,
            x: None,
            y: None,
        }
    }

    pub fn load_default() -> Self {
        WidgetConfig {
            kind: WidgetType::Load,
            sensor: DEFAULT_SENSOR.to_string(),
            threshold: DEFAULT_LOAD_THRESHOLD,
            normal_color: DEFAULT_NORMAL_COLOR.to_string(),
            alert_color: DEFAULT_ALERT_COLOR.to_string(),
            alert_enabled: true,
            font_size: DEFAULT_FONT_SIZE,
            text: String::new(),
            ram_unit: RamUnit::Mb,
            ram_show_unit: true,
            network_interface: String::new(),
            network_unit: NetworkUnit::Mbit,
            network_show_unit: true,
            network_arrows: true,
            network_arrow_style: ArrowStyle::Classic,
            x: None,
            y: None,
        }
    }

    pub fn ram_default() -> Self {
        WidgetConfig {
            kind: WidgetType::Ram,
            sensor: String::new(),
            threshold: DEFAULT_RAM_THRESHOLD,
            normal_color: DEFAULT_NORMAL_COLOR.to_string(),
            alert_color: DEFAULT_ALERT_COLOR.to_string(),
            alert_enabled: false,
            font_size: DEFAULT_FONT_SIZE,
            text: String::new(),
            ram_unit: RamUnit::Mb,
            ram_show_unit: true,
            network_interface: String::new(),
            network_unit: NetworkUnit::Mbit,
            network_show_unit: true,
            network_arrows: true,
            network_arrow_style: ArrowStyle::Classic,
            x: None,
            y: None,
        }
    }

    pub fn custom_default() -> Self {
        WidgetConfig {
            kind: WidgetType::Custom,
            sensor: DEFAULT_SENSOR.to_string(),
            threshold: 0.0,
            normal_color: DEFAULT_NORMAL_COLOR.to_string(),
            alert_color: DEFAULT_ALERT_COLOR.to_string(),
            alert_enabled: false,
            font_size: DEFAULT_FONT_SIZE,
            text: DEFAULT_CUSTOM_TEXT.to_string(),
            ram_unit: RamUnit::Mb,
            ram_show_unit: true,
            network_interface: String::new(),
            network_unit: NetworkUnit::Mbit,
            network_show_unit: true,
            network_arrows: true,
            network_arrow_style: ArrowStyle::Classic,
            x: None,
            y: None,
        }
    }

    pub fn network_default() -> Self {
        WidgetConfig {
            kind: WidgetType::Network,
            sensor: String::new(),
            threshold: 0.0,
            normal_color: DEFAULT_NORMAL_COLOR.to_string(),
            alert_color: DEFAULT_ALERT_COLOR.to_string(),
            alert_enabled: false,
            font_size: DEFAULT_FONT_SIZE,
            text: String::new(),
            ram_unit: RamUnit::Mb,
            ram_show_unit: true,
            network_interface: default_network_interface(),
            network_unit: NetworkUnit::Mbit,
            network_show_unit: true,
            network_arrows: true,
            network_arrow_style: ArrowStyle::Classic,
            x: None,
            y: None,
        }
    }

    pub fn custom_position(&self) -> Option<(i32, i32)> {
        match (self.x, self.y) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Config {
    pub widgets: Vec<WidgetConfig>,
    pub grouped: bool,
    pub move_locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            widgets: vec![WidgetConfig::temperature_default()],
            grouped: false,
            move_locked: false,
            language: None,
        }
    }
}

#[derive(Serialize)]
struct StoredWidgetConfig<'a> {
    #[serde(rename = "type")]
    kind: WidgetType,
    #[serde(skip_serializing_if = "Option::is_none")]
    sensor: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    threshold: Option<f64>,
    normal_color: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    alert_color: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alert_enabled: Option<bool>,
    font_size: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    show_unit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interface: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arrows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arrow_style: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    y: Option<i32>,
}

#[derive(Serialize)]
struct StoredConfig<'a> {
    widgets: Vec<StoredWidgetConfig<'a>>,
    grouped: bool,
    move_locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<&'a str>,
}

// --------------------------------------------------------------------------
// Formatting and validation helpers

pub fn parse_hex_color(value: &str, fallback: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() == 7
        && bytes[0] == b'#'
        && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
    {
        value.to_ascii_lowercase()
    } else {
        fallback.to_string()
    }
}

pub fn parse_hex_color_any(value: &Value, fallback: &str) -> String {
    match value {
        Value::String(s) => parse_hex_color(s, fallback),
        _ => fallback.to_string(),
    }
}

pub fn hex_to_rgb(value: &str) -> (u8, u8, u8) {
    let v = value.trim_start_matches('#');
    let parse = |i: usize| u8::from_str_radix(&v[i..i + 2], 16).unwrap_or(255);
    if v.len() == 6 {
        (parse(0), parse(2), parse(4))
    } else {
        (255, 255, 255)
    }
}

pub fn format_temperature(temp: Option<f64>) -> String {
    match temp {
        Some(t) => format!("{:.0}°C", t),
        None => "--".to_string(),
    }
}

pub fn format_load(load: Option<f64>) -> String {
    match load {
        Some(value) => format!("{:.0}%", value),
        None => "--".to_string(),
    }
}

pub fn format_ram_available(
    available_mib: Option<f64>,
    unit: RamUnit,
    show_unit: bool,
) -> String {
    let Some(value) = available_mib else {
        return "--".to_string();
    };
    let (number, suffix) = match unit {
        RamUnit::Mb => (format!("{:.0}", value), "Mb"),
        RamUnit::Gb => (format!("{:.1}", value / 1024.0), "Gb"),
    };
    if show_unit {
        format!("{}{}", number, suffix)
    } else {
        number
    }
}

pub fn parse_ram_available_mib(content: &str) -> Option<f64> {
    let mut available_kib = None;
    let mut free_kib = None;
    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(value) = rest
            .split_whitespace()
            .next()
            .and_then(|raw| raw.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
        else {
            continue;
        };
        match key.trim() {
            "MemAvailable" => available_kib = Some(value),
            "MemFree" => free_kib = Some(value),
            _ => {}
        }
    }
    available_kib.or(free_kib).map(|kib| kib / 1024.0)
}

pub fn read_ram_available_mib(path: &Path) -> Option<f64> {
    let content = fs::read_to_string(path).ok()?;
    parse_ram_available_mib(&content)
}

pub fn threshold_reached(value: f64, threshold: f64) -> bool {
    value >= threshold
}

pub fn threshold_below(value: f64, threshold: f64) -> bool {
    value < threshold
}

pub fn parse_proc_stat_for(line: &str, sensor: &str) -> Option<(u64, u64)> {
    let target = match sensor.trim() {
        "" | "auto" => "cpu",
        other => other,
    };
    for candidate in line.lines() {
        let trimmed = candidate.trim_start();
        let mut tokens = trimmed.split_whitespace();
        if tokens.next() != Some(target) {
            continue;
        }
        let mut fields = Vec::with_capacity(8);
        for token in tokens.take(8) {
            let value = token.parse::<u64>().ok()?;
            fields.push(value);
        }
        if fields.len() < 4 {
            return None;
        }
        let total = fields.iter().copied().fold(0u64, u64::saturating_add);
        let idle = fields[3];
        let iowait = fields.get(4).copied().unwrap_or(0);
        let idle_all = idle.saturating_add(iowait);
        return Some((total, idle_all));
    }
    None
}

#[cfg(test)]
pub fn parse_proc_stat_cpu(line: &str) -> Option<(u64, u64)> {
    parse_proc_stat_for(line, "auto")
}

pub fn normalize_load_sensor(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed == "auto" {
        return Some("auto".to_string());
    }
    if trimmed.len() > MAX_SENSOR_LENGTH {
        return None;
    }
    let digits = trimmed.strip_prefix("cpu")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = digits.parse::<u32>().ok()?;
    if format!("cpu{}", index) == trimmed {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn list_load_sensors_from_str(content: &str) -> Vec<String> {
    let mut has_auto = false;
    let mut cores: Vec<String> = Vec::new();
    for line in content.lines() {
        let Some(token) = line.split_whitespace().next() else {
            continue;
        };
        if token == "cpu" {
            has_auto = true;
        } else if let Some(core) = normalize_load_sensor(token) {
            if core != "auto" && !cores.contains(&core) {
                cores.push(core);
            }
        }
    }
    cores.sort_by_key(|key| {
        key.strip_prefix("cpu")
            .and_then(|digits| digits.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    let mut result = Vec::new();
    if has_auto {
        result.push("auto".to_string());
    }
    result.extend(cores);
    result
}

pub fn list_load_sensors(path: &Path) -> Vec<String> {
    let sensors = fs::read_to_string(path)
        .map(|content| list_load_sensors_from_str(&content))
        .unwrap_or_default();
    if sensors.is_empty() {
        vec!["auto".to_string()]
    } else {
        sensors
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoadReader {
    prev: Option<(u64, u64)>,
    selected: Option<String>,
}

impl LoadReader {
    pub fn new() -> Self {
        LoadReader {
            prev: None,
            selected: None,
        }
    }

    pub fn set_sensor(&mut self, sensor: &str) -> bool {
        let normalized =
            normalize_load_sensor(sensor).unwrap_or_else(|| "auto".to_string());
        if self.selected.as_deref() != Some(normalized.as_str()) {
            self.selected = Some(normalized);
            self.prev = None;
            true
        } else {
            false
        }
    }

    pub fn current_sensor(&self) -> &str {
        self.selected.as_deref().unwrap_or("auto")
    }

    pub fn read(&mut self) -> Option<f64> {
        self.read_from(Path::new("/proc/stat"))
    }

    pub fn read_sensor(&mut self, sensor: &str) -> Option<f64> {
        self.set_sensor(sensor);
        self.read()
    }

    pub fn read_from(&mut self, path: &Path) -> Option<f64> {
        match fs::read_to_string(path) {
            Ok(content) => self.update_from_str(&content),
            Err(_) => {
                self.prev = None;
                None
            }
        }
    }

    #[cfg(test)]
    pub fn update_from_str_for(&mut self, content: &str, sensor: &str) -> Option<f64> {
        self.set_sensor(sensor);
        self.update_from_str(content)
    }

    pub fn update_from_str(&mut self, content: &str) -> Option<f64> {
        let sensor = self.current_sensor().to_string();
        let target = if sensor == "auto" { "cpu" } else { sensor.as_str() };
        let Some(line) = content.lines().map(str::trim_start).find(|line| {
            line.split_whitespace().next() == Some(target)
        }) else {
            self.prev = None;
            return None;
        };
        let Some((total, idle_all)) = parse_proc_stat_for(line, &sensor) else {
            self.prev = None;
            return None;
        };
        let Some((prev_total, prev_idle)) = self.prev else {
            self.prev = Some((total, idle_all));
            return None;
        };
        if total < prev_total {
            self.prev = None;
            return None;
        }
        let dtotal = total - prev_total;
        if dtotal == 0 {
            self.prev = None;
            return None;
        }
        let mut didle = idle_all.saturating_sub(prev_idle);
        if didle > dtotal {
            didle = dtotal;
        }
        let busy = dtotal - didle;
        let load = (100.0 * busy as f64 / dtotal as f64).clamp(0.0, 100.0);
        self.prev = Some((total, idle_all));
        Some(load)
    }
}

pub fn normalize_network_interface(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > NETWORK_INTERFACE_MAX_LEN {
        return None;
    }
    if trimmed
        .chars()
        .all(|c| c.is_ascii_graphic() && c != ':' && c != '/')
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn default_route_interface(content: &str) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for line in content.lines().skip(1) {
        let columns: Vec<&str> = line.split_whitespace().collect();
        if columns.len() < 8 {
            continue;
        }
        if columns[1] != "00000000" || columns[7] != "00000000" {
            continue;
        }
        let metric = columns[6].parse::<u32>().unwrap_or(u32::MAX);
        if best
            .as_ref()
            .map(|(best_metric, _)| metric < *best_metric)
            .unwrap_or(true)
        {
            best = Some((metric, columns[0].to_string()));
        }
    }
    best.map(|(_, name)| name)
}

pub fn list_network_interfaces_in(
    net_root: &Path,
    route_path: &Path,
) -> Vec<NetworkInterface> {
    let default_route = fs::read_to_string(route_path)
        .ok()
        .and_then(|content| default_route_interface(&content));
    let mut interfaces = Vec::new();
    let Ok(entries) = fs::read_dir(net_root) else {
        return interfaces;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.is_empty() || name == "lo" {
            continue;
        }
        let base = net_root.join(&name);
        let is_wifi = base.join("wireless").exists() || base.join("phy80211").exists();
        let is_wired = !is_wifi && base.join("device").exists();
        let kind = if is_wifi {
            InterfaceKind::Wifi
        } else if is_wired {
            InterfaceKind::Wired
        } else {
            InterfaceKind::Other
        };
        let operstate = fs::read_to_string(base.join("operstate")).unwrap_or_default();
        let active = match &default_route {
            Some(route) => route == &name,
            None => operstate.trim() == "up",
        };
        interfaces.push(NetworkInterface { name, kind, active });
    }
    interfaces.sort_by(|a, b| {
        let rank = |kind: InterfaceKind| match kind {
            InterfaceKind::Wifi | InterfaceKind::Wired => 0,
            InterfaceKind::Other => 1,
        };
        (!a.active, rank(a.kind), &a.name).cmp(&(!b.active, rank(b.kind), &b.name))
    });
    interfaces
}

pub fn list_network_interfaces() -> Vec<NetworkInterface> {
    list_network_interfaces_in(
        Path::new("/sys/class/net"),
        Path::new("/proc/net/route"),
    )
}

pub fn default_network_interface() -> String {
    list_network_interfaces()
        .into_iter()
        .next()
        .map(|interface| interface.name)
        .unwrap_or_default()
}

pub fn parse_net_dev_counters(content: &str, interface: &str) -> Option<(u64, u64)> {
    for line in content.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() != interface {
            continue;
        }
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.len() < 9 {
            return None;
        }
        let rx = fields[0].parse::<u64>().ok()?;
        let tx = fields[8].parse::<u64>().ok()?;
        return Some((rx, tx));
    }
    None
}

#[derive(Clone, Debug, Default)]
pub struct NetworkReader {
    prev: Option<(String, u64, u64, f64)>,
    selected: Option<String>,
}

impl NetworkReader {
    pub fn new() -> Self {
        NetworkReader {
            prev: None,
            selected: None,
        }
    }

    pub fn set_interface(&mut self, interface: &str) -> bool {
        if self.selected.as_deref() != Some(interface) {
            self.selected = Some(interface.to_string());
            self.prev = None;
            true
        } else {
            false
        }
    }

    pub fn read(&mut self, interface: &str, now: f64) -> Option<(f64, f64)> {
        self.read_from(Path::new("/proc/net/dev"), interface, now)
    }

    pub fn read_from(
        &mut self,
        path: &Path,
        interface: &str,
        now: f64,
    ) -> Option<(f64, f64)> {
        match fs::read_to_string(path) {
            Ok(content) => self.update_from_str(&content, interface, now),
            Err(_) => {
                self.prev = None;
                None
            }
        }
    }

    #[cfg(test)]
    pub fn update_from_str_for(
        &mut self,
        content: &str,
        interface: &str,
        now: f64,
    ) -> Option<(f64, f64)> {
        self.update_from_str(content, interface, now)
    }

    pub fn update_from_str(
        &mut self,
        content: &str,
        interface: &str,
        now: f64,
    ) -> Option<(f64, f64)> {
        let Some((rx, tx)) = parse_net_dev_counters(content, interface) else {
            self.prev = None;
            return None;
        };
        if !now.is_finite() {
            self.prev = None;
            return None;
        }
        match &self.prev {
            Some((prev_if, prev_rx, prev_tx, prev_time)) if prev_if == interface => {
                let dt = now - *prev_time;
                if dt <= 0.0 || rx < *prev_rx || tx < *prev_tx {
                    self.prev = Some((interface.to_string(), rx, tx, now));
                    return None;
                }
                let rx_bps = (rx - *prev_rx) as f64 * 8.0 / dt;
                let tx_bps = (tx - *prev_tx) as f64 * 8.0 / dt;
                self.prev = Some((interface.to_string(), rx, tx, now));
                Some((rx_bps, tx_bps))
            }
            _ => {
                self.prev = Some((interface.to_string(), rx, tx, now));
                None
            }
        }
    }
}

pub fn format_network_speed(
    rates: Option<(f64, f64)>,
    unit: NetworkUnit,
    show_unit: bool,
    arrows: bool,
    arrow_style: ArrowStyle,
) -> String {
    let Some((rx_bps, tx_bps)) = rates else {
        return "--".to_string();
    };
    let rx = if rx_bps.is_finite() { rx_bps.max(0.0) } else { 0.0 };
    let tx = if tx_bps.is_finite() { tx_bps.max(0.0) } else { 0.0 };
    let divisor = match unit {
        NetworkUnit::Mbit => 1_000_000.0,
        NetworkUnit::Mbyte => 8_000_000.0,
    };
    let rx_num = format!("{:.2}", rx / divisor);
    let tx_num = format!("{:.2}", tx / divisor);
    let unit_label = unit.label();
    let rx_value = if show_unit {
        format!("{} {}", rx_num, unit_label)
    } else {
        rx_num
    };
    let tx_value = if show_unit {
        format!("{} {}", tx_num, unit_label)
    } else {
        tx_num
    };
    if arrows {
        format!(
            "{} {} {} {}",
            arrow_style.down(),
            rx_value,
            arrow_style.up(),
            tx_value
        )
    } else {
        format!("{} {}", rx_value, tx_value)
    }
}

fn finite_float(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => {
            let text = s.trim().replace(',', ".");
            text.parse::<f64>().ok().filter(|v| v.is_finite())
        }
    }
}

fn valid_int(value: &Value) -> Option<i32> {
    match value {
        Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i32::try_from(i).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= i32::MIN as f64 && f <= i32::MAX as f64 {
                    Some(f as i32)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::String(s) => s.trim().parse::<i32>().ok(),
    }
}

pub fn millidegrees(raw: Option<&str>) -> Option<f64> {
    let value = raw?.trim().parse::<i64>().ok()?;
    let celsius = value as f64 / 1000.0;
    if !celsius.is_finite()
        || celsius < TEMP_VALID_MIN
        || celsius >= TEMP_VALID_MAX
        || SENSOR_SENTINELS.contains(&celsius)
    {
        return None;
    }
    Some(celsius)
}

// --------------------------------------------------------------------------
// Configuration

fn parse_widget_config(obj: &serde_json::Map<String, Value>, kind: WidgetType) -> WidgetConfig {
    let default = match kind {
        WidgetType::Temperature => WidgetConfig::temperature_default(),
        WidgetType::Load => WidgetConfig::load_default(),
        WidgetType::Ram => WidgetConfig::ram_default(),
        WidgetType::Custom => WidgetConfig::custom_default(),
        WidgetType::Network => WidgetConfig::network_default(),
    };
    let mut widget = default.clone();

    match kind {
        WidgetType::Temperature => {
            if let Some(Value::String(sensor)) = obj.get("sensor") {
                let sensor = sensor.trim();
                if !sensor.is_empty() && sensor.len() <= MAX_SENSOR_LENGTH {
                    widget.sensor = sensor.to_string();
                }
            }
        }
        WidgetType::Load => {
            if let Some(Value::String(sensor)) = obj.get("sensor") {
                if let Some(sensor) = normalize_load_sensor(sensor) {
                    widget.sensor = sensor;
                }
            }
        }
        WidgetType::Ram | WidgetType::Custom => {}
        WidgetType::Network => {
            if let Some(Value::String(interface)) = obj.get("interface") {
                if let Some(interface) = normalize_network_interface(interface) {
                    widget.network_interface = interface;
                }
            }
            let unit_value = obj
                .get("network_unit")
                .or_else(|| obj.get("unit"));
            if let Some(Value::String(unit)) = unit_value {
                if let Some(unit) = NetworkUnit::parse(unit) {
                    widget.network_unit = unit;
                }
            }
            let show_unit_value = obj.get("network_show_unit").or_else(|| obj.get("show_unit"));
            if let Some(Value::Bool(show_unit)) = show_unit_value {
                widget.network_show_unit = *show_unit;
            }
            if let Some(Value::Bool(arrows)) = obj.get("arrows") {
                widget.network_arrows = *arrows;
            }
            if let Some(Value::String(style)) = obj.get("arrow_style") {
                if let Some(style) = ArrowStyle::parse(style) {
                    widget.network_arrow_style = style;
                }
            }
        }
    }

    match kind {
        WidgetType::Custom => {
            if let Some(Value::String(text)) = obj.get("text") {
                let len = text.chars().count();
                if (CUSTOM_TEXT_MIN..=CUSTOM_TEXT_MAX).contains(&len) {
                    widget.text = text.clone();
                }
            }
        }
        WidgetType::Temperature | WidgetType::Load | WidgetType::Ram => {
            let (threshold_min, threshold_max) = match kind {
                WidgetType::Temperature => (THRESHOLD_MIN, THRESHOLD_MAX),
                WidgetType::Load => (LOAD_THRESHOLD_MIN, LOAD_THRESHOLD_MAX),
                WidgetType::Ram => (RAM_THRESHOLD_MIN, RAM_THRESHOLD_MAX),
                WidgetType::Network | WidgetType::Custom => unreachable!(),
            };
            if let Some(value) = obj.get("threshold") {
                if let Some(t) = finite_float(value) {
                    if (threshold_min..=threshold_max).contains(&t) {
                        widget.threshold = t;
                    }
                }
            }
            if let Some(value) = obj.get("alert_color") {
                widget.alert_color = parse_hex_color_any(value, DEFAULT_ALERT_COLOR);
            }
            if let Some(Value::Bool(enabled)) = obj.get("alert_enabled") {
                widget.alert_enabled = *enabled;
            }
            if kind == WidgetType::Ram {
                if let Some(Value::String(unit)) = obj.get("unit") {
                    if let Some(unit) = RamUnit::parse(unit) {
                        widget.ram_unit = unit;
                    }
                }
                if let Some(Value::Bool(show_unit)) = obj.get("show_unit") {
                    widget.ram_show_unit = *show_unit;
                }
            }
        }
        WidgetType::Network => {}
    }

    if let Some(value) = obj.get("normal_color") {
        widget.normal_color = parse_hex_color_any(value, DEFAULT_NORMAL_COLOR);
    }

    if let Some(value) = obj.get("font_size") {
        if let Some(size) = valid_int(value) {
            if (FONT_SIZE_MIN..=FONT_SIZE_MAX).contains(&size) {
                widget.font_size = size;
            }
        }
    }

    let x = obj
        .get("x")
        .and_then(valid_int)
        .filter(|v| (COORD_MIN..=COORD_MAX).contains(v));
    let y = obj
        .get("y")
        .and_then(valid_int)
        .filter(|v| (COORD_MIN..=COORD_MAX).contains(v));
    if let (Some(x), Some(y)) = (x, y) {
        widget.x = Some(x);
        widget.y = Some(y);
    }
    widget
}

pub fn normalize_config(data: &Value) -> Config {
    let mut cfg = Config::default();
    let Some(obj) = data.as_object() else {
        return cfg;
    };

    if let Some(Value::Array(items)) = obj.get("widgets") {
        let mut widgets = Vec::new();
        let mut seen_temperature = false;
        let mut seen_load = false;
        let mut seen_ram = false;
        let mut seen_network = false;
        for item in items {
            let Some(widget_obj) = item.as_object() else {
                continue;
            };
            let Some(Value::String(kind)) = widget_obj.get("type") else {
                continue;
            };
            let kind = match kind.as_str() {
                "temperature" => {
                    if seen_temperature {
                        continue;
                    }
                    seen_temperature = true;
                    WidgetType::Temperature
                }
                "load" => {
                    if seen_load {
                        continue;
                    }
                    seen_load = true;
                    WidgetType::Load
                }
                "ram" => {
                    if seen_ram {
                        continue;
                    }
                    seen_ram = true;
                    WidgetType::Ram
                }
                "network" => {
                    if seen_network {
                        continue;
                    }
                    seen_network = true;
                    WidgetType::Network
                }
                "custom" => WidgetType::Custom,
                _ => continue,
            };
            widgets.push(parse_widget_config(widget_obj, kind));
        }
        cfg.widgets = widgets;
    }

    if let Some(Value::Bool(grouped)) = obj.get("grouped") {
        cfg.grouped = *grouped;
    }
    if let Some(Value::Bool(move_locked)) = obj.get("move_locked") {
        cfg.move_locked = *move_locked;
    }
    if let Some(Value::String(language)) = obj.get("language") {
        match language.as_str() {
            LANGUAGE_RU => cfg.language = Some(LANGUAGE_RU.to_string()),
            LANGUAGE_EN => cfg.language = Some(LANGUAGE_EN.to_string()),
            _ => {}
        }
    }
    cfg
}

pub fn load_config(path: &Path) -> Config {
    let Ok(mut file) = File::open(path) else {
        return Config::default();
    };
    let mut raw = Vec::new();
    if Read::by_ref(&mut file)
        .take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() > MAX_CONFIG_BYTES
    {
        return Config::default();
    }
    let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
        return Config::default();
    };
    normalize_config(&value)
}

fn ensure_existing_private_dir(parent: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(parent)?;
    let mode = meta.permissions().mode();
    let private_group = meta.gid() == unsafe { libc::getegid() };
    if mode & 0o002 != 0 || (mode & 0o020 != 0 && !private_group) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "parent directory is writable by group or others",
        ));
    }
    Ok(())
}

fn ensure_private_dir(parent: &Path) -> std::io::Result<()> {
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    if parent.is_dir() {
        return ensure_existing_private_dir(parent);
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true).mode(0o700);
    match builder.create(parent) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && parent.is_dir() => {
            ensure_existing_private_dir(parent)
        }
        Err(err) => Err(err),
    }
}

fn unique_temp_name(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let base = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..100u32 {
        let name = format!(".{}.{}.{}.{}.tmp", base, std::process::id(), nanos, attempt);
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!(".{}.{}.tmp", base, std::process::id()))
}

pub fn atomic_write(path: &Path, content: &[u8], mode: u32) -> std::io::Result<()> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let parent = absolute
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    ensure_private_dir(&parent)?;

    let tmp = unique_temp_name(&absolute);
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(content)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &absolute)?;
        if let Ok(dir) = File::open(&parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn save_config(path: &Path, cfg: &Config) -> std::io::Result<()> {
    let widgets = cfg
        .widgets
        .iter()
        .map(|widget| {
            let sensor = match widget.kind {
                WidgetType::Temperature | WidgetType::Load => Some(widget.sensor.as_str()),
                WidgetType::Ram | WidgetType::Custom | WidgetType::Network => None,
            };
            let (threshold, alert_color, alert_enabled) = match widget.kind {
                WidgetType::Temperature | WidgetType::Load | WidgetType::Ram => (
                    Some(widget.threshold),
                    Some(widget.alert_color.as_str()),
                    Some(widget.alert_enabled),
                ),
                WidgetType::Custom | WidgetType::Network => (None, None, None),
            };
            let text = match widget.kind {
                WidgetType::Custom => Some(widget.text.as_str()),
                WidgetType::Temperature
                | WidgetType::Load
                | WidgetType::Ram
                | WidgetType::Network => None,
            };
            let (unit, show_unit) = match widget.kind {
                WidgetType::Ram => (
                    Some(widget.ram_unit.as_str()),
                    Some(widget.ram_show_unit),
                ),
                WidgetType::Network => (
                    Some(widget.network_unit.as_str()),
                    Some(widget.network_show_unit),
                ),
                WidgetType::Temperature | WidgetType::Load | WidgetType::Custom => (None, None),
            };
            let interface = match widget.kind {
                WidgetType::Network => Some(widget.network_interface.as_str()),
                _ => None,
            };
            let arrows = match widget.kind {
                WidgetType::Network => Some(widget.network_arrows),
                _ => None,
            };
            let arrow_style = match widget.kind {
                WidgetType::Network => Some(widget.network_arrow_style.as_str()),
                _ => None,
            };
            let (x, y) = match (widget.x, widget.y) {
                (Some(x), Some(y)) => (Some(x), Some(y)),
                _ => (None, None),
            };
            StoredWidgetConfig {
                kind: widget.kind,
                sensor,
                threshold,
                normal_color: &widget.normal_color,
                alert_color,
                alert_enabled,
                font_size: widget.font_size,
                text,
                unit,
                show_unit,
                interface,
                arrows,
                arrow_style,
                x,
                y,
            }
        })
        .collect();
    let stored = StoredConfig {
        widgets,
        grouped: cfg.grouped,
        move_locked: cfg.move_locked,
        language: cfg.language.as_deref(),
    };
    let mut payload = serde_json::to_string_pretty(&stored)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    payload.push('\n');
    atomic_write(path, payload.as_bytes(), 0o600)
}

fn env_abs_dir(env: &HashMap<String, String>, key: &str) -> Option<PathBuf> {
    let value = env.get(key)?;
    if value.starts_with('/') {
        Some(PathBuf::from(value))
    } else {
        None
    }
}

fn home_dir(env: &HashMap<String, String>) -> PathBuf {
    if let Some(home) = env.get("HOME") {
        if home.starts_with('/') {
            return PathBuf::from(home);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if home.starts_with('/') {
            return PathBuf::from(home);
        }
    }
    PathBuf::from("/")
}

fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(path)
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub config_path: PathBuf,
    pub autostart_path: PathBuf,
    pub executable_path: PathBuf,
}

impl AppPaths {
    pub fn new(executable: &Path, env: &HashMap<String, String>) -> Self {
        let home = home_dir(env);
        let config_home = env_abs_dir(env, "XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"));

        let config_path = match env.get("HEALTH_WIDGET_CONFIG") {
            Some(override_path) if !override_path.is_empty() => {
                let expanded = expand_tilde(override_path);
                if expanded.is_absolute() {
                    expanded
                } else {
                    std::env::current_dir()
                        .unwrap_or_else(|_| PathBuf::from("."))
                        .join(expanded)
                }
            }
            _ => config_home.join("health-widget").join("config.json"),
        };

        let resolved_exe = fs::canonicalize(executable).unwrap_or_else(|_| {
            if executable.is_absolute() {
                executable.to_path_buf()
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(executable)
            }
        });

        AppPaths {
            config_path,
            autostart_path: config_home
                .join("autostart")
                .join("health-widget.desktop"),
            executable_path: resolved_exe,
        }
    }

    pub fn from_process() -> Self {
        let env: HashMap<String, String> = std::env::vars().collect();
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("health-widget"));
        AppPaths::new(&exe, &env)
    }

    pub fn load_config(&self) -> Config {
        load_config(&self.config_path)
    }

    pub fn save_config(&self, cfg: &Config) -> std::io::Result<()> {
        save_config(&self.config_path, cfg)
    }
}

// --------------------------------------------------------------------------
// Sensors

#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    pub key: String,
    pub name: String,
    pub label: String,
    pub path: PathBuf,
    pub temp: Option<f64>,
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.trim().to_string())
}

fn add_sensor(
    sensors: &mut Vec<Sensor>,
    used_keys: &mut HashSet<String>,
    name: &str,
    label: &str,
    path: &Path,
    temp: Option<f64>,
) {
    let base = format!("{}:{}", name, label);
    let mut key = base.clone();
    if used_keys.contains(&key) {
        key = format!("{}@{}", base, path.display());
        let mut suffix = 2;
        while used_keys.contains(&key) {
            key = format!("{}@{}#{}", base, path.display(), suffix);
            suffix += 1;
        }
    }
    used_keys.insert(key.clone());
    sensors.push(Sensor {
        key,
        name: name.to_string(),
        label: label.to_string(),
        path: path.to_path_buf(),
        temp,
    });
}

fn thermal_is_duplicate(zone_type: &str, sensors: &[Sensor]) -> bool {
    let normalized = zone_type.to_lowercase().replace('-', "_");
    for sensor in sensors {
        if sensor.temp.is_none() {
            continue;
        }
        if CPU_THERMAL_DUPLICATES.contains(&normalized.as_str())
            && CPU_HWMON_NAMES.contains(&sensor.name.to_lowercase().as_str())
        {
            return true;
        }
        let haystack = format!("{} {}", sensor.name, sensor.label)
            .to_lowercase()
            .replace('-', "_");
        if haystack.contains(&normalized) {
            return true;
        }
    }
    false
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    entries
}

pub fn list_sensors(sysfs_root: &Path) -> Vec<Sensor> {
    let mut sensors: Vec<Sensor> = Vec::new();
    let mut used_keys: HashSet<String> = HashSet::new();

    let hwmon_root = sysfs_root.join("class").join("hwmon");
    for hw in sorted_entries(&hwmon_root) {
        let Some(name) = hw.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("hwmon") || !hw.is_dir() {
            continue;
        }
        let name = read_text(&hw.join("name")).unwrap_or_else(|| name.to_string());
        for inp in sorted_entries(&hw) {
            let Some(fname) = inp.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !(fname.starts_with("temp") && fname.ends_with("_input")) {
                continue;
            }
            let base_name = &fname[..fname.len() - "_input".len()];
            let base = hw.join(base_name);
            let label = read_text(&base.with_file_name(format!("{}_label", base_name)))
                .unwrap_or_else(|| base_name.to_string());
            let temp = millidegrees(read_text(&inp).as_deref());
            add_sensor(&mut sensors, &mut used_keys, &name, &label, &inp, temp);
        }
    }

    let thermal_root = sysfs_root.join("class").join("thermal");
    let mut thermal: Vec<(String, PathBuf, Option<f64>)> = Vec::new();
    for zone in sorted_entries(&thermal_root) {
        let Some(zname) = zone.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !zname.starts_with("thermal_zone") || !zone.is_dir() {
            continue;
        }
        let Some(zone_type) = read_text(&zone.join("type")) else {
            continue;
        };
        if zone_type.is_empty() {
            continue;
        }
        let path = zone.join("temp");
        let temp = millidegrees(read_text(&path).as_deref());
        thermal.push((zone_type, path, temp));
    }

    let has_cpu_hwmon = sensors
        .iter()
        .any(|s| s.temp.is_some() && hwmon_is_cpu_like(s));
    let chosen: Vec<&(String, PathBuf, Option<f64>)> = thermal
        .iter()
        .filter(|(zone_type, _, _)| {
            !has_cpu_hwmon || KNOWN_THERMAL_TYPES.contains(&zone_type.to_lowercase().as_str())
        })
        .collect();
    for (zone_type, path, temp) in chosen {
        if thermal_is_duplicate(zone_type, &sensors) {
            continue;
        }
        add_sensor(
            &mut sensors,
            &mut used_keys,
            "thermal",
            zone_type,
            path,
            *temp,
        );
    }
    sensors
}

fn valid_auto(temp: Option<f64>) -> bool {
    matches!(temp, Some(t) if (TEMP_AUTO_MIN..=TEMP_AUTO_MAX).contains(&t))
}

fn sensor_matches(sensor: &Sensor, name: &str, label_part: &str) -> bool {
    sensor.name.eq_ignore_ascii_case(name)
        && sensor.label.to_lowercase().contains(&label_part.to_lowercase())
}

fn hwmon_is_cpu_like(sensor: &Sensor) -> bool {
    let name = sensor.name.to_lowercase();
    let label = sensor.label.to_lowercase();
    if CPU_HWMON_NAMES.contains(&name.as_str()) {
        return true;
    }
    let haystack = format!("{} {}", name, label);
    ["cpu", "package", "tctl", "tdie", "tccd", "soc", "pkg"]
        .iter()
        .any(|token| haystack.contains(token))
}

fn is_cpu_like(sensor: &Sensor) -> bool {
    let name = sensor.name.to_lowercase();
    if name == "thermal" {
        let zone = sensor.label.to_lowercase().replace('-', "_");
        if KNOWN_THERMAL_TYPES.contains(&zone.as_str()) {
            return true;
        }
        return [
            "cpu", "pkg", "soc", "tcpu", "tctl", "tdie", "tccd", "x86", "core", "big",
            "little", "mtk", "imx", "rockchip", "exynos", "tegra", "bcm2835", "sun8i", "aml",
            "qcom",
        ]
        .iter()
        .any(|token| zone.contains(token));
    }
    hwmon_is_cpu_like(sensor)
}

pub fn auto_sensor_key(sensors: &[Sensor]) -> Option<String> {
    let mut priority_sensors: Vec<&Sensor> = Vec::new();
    for (name, label_part) in AUTO_PRIORITIES {
        for sensor in sensors {
            if sensor_matches(sensor, name, label_part) {
                priority_sensors.push(sensor);
            }
        }
    }
    if let Some(sensor) = priority_sensors
        .iter()
        .find(|s| valid_auto(s.temp))
    {
        return Some(sensor.key.clone());
    }
    if let Some(sensor) = sensors
        .iter()
        .find(|s| valid_auto(s.temp) && is_cpu_like(s))
    {
        return Some(sensor.key.clone());
    }
    if let Some(sensor) = sensors.iter().find(|s| valid_auto(s.temp)) {
        return Some(sensor.key.clone());
    }
    None
}

#[derive(Clone, Debug)]
pub struct SensorReader {
    pub sysfs_root: PathBuf,
    pub rescan_interval: f64,
    selected: Option<String>,
    sensor: Option<Sensor>,
    fallback: bool,
    next_scan: f64,
}

impl Default for SensorReader {
    fn default() -> Self {
        SensorReader::new(PathBuf::from("/sys"), DEFAULT_SENSOR_RESCAN_INTERVAL)
    }
}

impl SensorReader {
    pub fn new(sysfs_root: PathBuf, rescan_interval: f64) -> Self {
        SensorReader {
            sysfs_root,
            rescan_interval,
            selected: None,
            sensor: None,
            fallback: false,
            next_scan: 0.0,
        }
    }

    fn scan(&self, selected: &str) -> (Option<Sensor>, bool) {
        let sensors = list_sensors(&self.sysfs_root);
        let mut fallback = false;
        let mut sensor: Option<Sensor> = None;
        if selected != "auto" {
            sensor = sensors
                .iter()
                .find(|s| s.key == selected && s.temp.is_some())
                .cloned();
            if sensor.is_none() {
                fallback = true;
            }
        }
        if sensor.is_none() {
            if let Some(key) = auto_sensor_key(&sensors) {
                sensor = sensors.into_iter().find(|s| s.key == key);
            }
        }
        (sensor, fallback)
    }

    fn resolve(&mut self, selected: &str, now: f64) -> (Option<Sensor>, bool) {
        let (sensor, fallback) = self.scan(selected);
        self.sensor = sensor.clone();
        self.fallback = fallback;
        self.next_scan = now + self.rescan_interval;
        (sensor, fallback)
    }

    fn result(sensor: Option<Sensor>, temp: Option<f64>) -> (Option<f64>, Option<Sensor>) {
        match sensor {
            None => (None, None),
            Some(mut s) => {
                s.temp = temp;
                (temp, Some(s))
            }
        }
    }

    pub fn read_temperature(
        &mut self,
        selected: &str,
        now: f64,
    ) -> (Option<f64>, Option<Sensor>) {
        let selected = if selected.is_empty() { "auto" } else { selected };
        if self.selected.as_deref() != Some(selected) {
            self.selected = Some(selected.to_string());
            self.sensor = None;
            self.fallback = false;
            self.next_scan = 0.0;
        }

        if let Some(cached) = self.sensor.clone() {
            if selected == "auto" && now >= self.next_scan {
                let (sensor, _fallback) = self.resolve(selected, now);
                if let Some(s) = sensor {
                    return Self::result(Some(s.clone()), s.temp);
                }
                let temp = millidegrees(read_text(&cached.path).as_deref());
                if temp.is_some() {
                    self.sensor = Some(cached.clone());
                    return Self::result(Some(cached), temp);
                }
                return (None, None);
            }
            let retry_fallback =
                self.fallback && selected != "auto" && now >= self.next_scan;
            if retry_fallback {
                let (sensor, _fallback) = self.resolve(selected, now);
                let Some(s) = sensor else {
                    return (None, None);
                };
                return Self::result(Some(s.clone()), s.temp);
            }
            let temp = millidegrees(read_text(&cached.path).as_deref());
            if temp.is_some() {
                return Self::result(Some(cached), temp);
            }
            self.sensor = None;
            let (sensor, _fallback) = self.resolve(selected, now);
            let Some(s) = sensor else {
                return (None, None);
            };
            return Self::result(Some(s.clone()), s.temp);
        }

        if now < self.next_scan {
            return (None, None);
        }
        let (sensor, _fallback) = self.resolve(selected, now);
        let Some(s) = sensor else {
            return (None, None);
        };
        Self::result(Some(s.clone()), s.temp)
    }
}

// --------------------------------------------------------------------------
// Window geometry

pub type Rect = (i32, i32, i32, i32);

pub fn clamp_rect(x: i32, y: i32, width: i32, height: i32, rect: Rect) -> (i32, i32) {
    let (rx, ry, rw, rh) = rect;
    let min_x = rx;
    let max_x = (rx + rw - width).max(rx);
    let min_y = ry;
    let max_y = (ry + rh - height).max(ry);
    (x.max(min_x).min(max_x), y.max(min_y).min(max_y))
}

pub fn initial_position(width: i32, height: i32, monitor: Rect) -> (i32, i32) {
    let (mx, my, mw, mh) = monitor;
    let x = mx + (mw - width) / 2;
    let y = my + mh - height - WINDOW_MARGIN_Y;
    clamp_rect(x, y, width, height, monitor)
}

pub fn overlap_area(x: i32, y: i32, width: i32, height: i32, rect: Rect) -> i32 {
    let (rx, ry, rw, rh) = rect;
    let left = x.max(rx);
    let top = y.max(ry);
    let right = (x + width).min(rx + rw);
    let bottom = (y + height).min(ry + rh);
    if right <= left || bottom <= top {
        return 0;
    }
    (right - left) * (bottom - top)
}

pub fn distance_sq_to_rect(cx: i32, cy: i32, rect: Rect) -> i64 {
    let (rx, ry, rw, rh) = rect;
    let dx = (rx - cx).max(0).max(cx - (rx + rw)) as i64;
    let dy = (ry - cy).max(0).max(cy - (ry + rh)) as i64;
    dx * dx + dy * dy
}

pub fn clamp_to_monitors(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    monitors: &[Rect],
) -> (i32, i32) {
    if monitors.is_empty() {
        return (x.max(0), y.max(0));
    }
    let center_x = x + width / 2;
    let center_y = y + height / 2;
    let rect = *monitors
        .iter()
        .max_by_key(|&&r| {
            (
                overlap_area(x, y, width, height, r),
                -distance_sq_to_rect(center_x, center_y, r),
            )
        })
        .unwrap();
    clamp_rect(x, y, width, height, rect)
}

pub fn clamp_group_delta(
    rects: &[(i32, i32, i32, i32)],
    monitors: &[Rect],
    dx: i32,
    dy: i32,
) -> (i32, i32) {
    if rects.is_empty() {
        return (dx, dy);
    }
    if monitors.is_empty() {
        let min_dx = rects.iter().map(|&(x, _, _, _)| -x).max().unwrap_or(0);
        let min_dy = rects.iter().map(|&(_, y, _, _)| -y).max().unwrap_or(0);
        return (dx.max(min_dx), dy.max(min_dy));
    }

    let mut min_dx = i32::MIN;
    let mut max_dx = i32::MAX;
    let mut min_dy = i32::MIN;
    let mut max_dy = i32::MAX;
    for &(x, y, w, h) in rects {
        let center_x = x + w / 2;
        let center_y = y + h / 2;
        let monitor = *monitors
            .iter()
            .max_by_key(|&&r| {
                (
                    overlap_area(x, y, w, h, r),
                    -distance_sq_to_rect(center_x, center_y, r),
                )
            })
            .unwrap();
        let (rx, ry, rw, rh) = monitor;
        let lo_dx = rx - x;
        let hi_dx = (rx + rw - w).max(rx) - x;
        let lo_dy = ry - y;
        let hi_dy = (ry + rh - h).max(ry) - y;
        min_dx = min_dx.max(lo_dx);
        max_dx = max_dx.min(hi_dx);
        min_dy = min_dy.max(lo_dy);
        max_dy = max_dy.min(hi_dy);
    }

    let clamped_dx = if min_dx > max_dx {
        min_dx
    } else {
        dx.clamp(min_dx, max_dx)
    };
    let clamped_dy = if min_dy > max_dy {
        min_dy
    } else {
        dy.clamp(min_dy, max_dy)
    };
    (clamped_dx, clamped_dy)
}

#[allow(dead_code)]
pub fn monitor_containing(x: i32, y: i32, monitors: &[Rect]) -> Option<Rect> {
    monitors
        .iter()
        .copied()
        .find(|(mx, my, mw, mh)| x >= *mx && x < mx + mw && y >= *my && y < my + mh)
}

// --------------------------------------------------------------------------
// Autostart

pub fn desktop_exec_arg(arg: &str) -> String {
    let mut value = arg.replace(['\n', '\r'], " ");
    value = value.replace('%', "%%");
    let mut escaped = String::new();
    for ch in value.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("\"{}\"", escaped)
}

pub const AUTOSTART_NAME: &str = "Health Widget";

pub fn autostart_content(executable_path: &Path) -> String {
    let exec = desktop_exec_arg(
        &executable_path
            .to_string_lossy()
            .into_owned(),
    );
    format!(
        "[Desktop Entry]\nVersion=1.0\nType=Application\nName={}\nComment=Minimal system health widget\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        AUTOSTART_NAME, exec
    )
}

pub fn set_autostart(path: &Path, enabled: bool, executable_path: &Path) -> std::io::Result<()> {
    if enabled {
        let content = autostart_content(executable_path);
        atomic_write(path, content.as_bytes(), 0o644)
    } else {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
}

fn parse_desktop_entry(content: &str) -> HashMap<String, String> {
    let mut entry = HashMap::new();
    for line in content.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_string();
            entry.entry(key).or_insert_with(|| value.trim().to_string());
        }
    }
    entry
}

fn autostart_disabled(entry: &HashMap<String, String>) -> bool {
    entry
        .get("Hidden")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || entry
            .get("X-GNOME-Autostart-enabled")
            .is_some_and(|v| v.eq_ignore_ascii_case("false"))
}

fn read_desktop(path: &Path) -> Option<(String, HashMap<String, String>)> {
    let mut file = File::open(path).ok()?;
    let mut raw = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_DESKTOP_BYTES as u64)
        .read_to_end(&mut raw)
        .ok()?;
    let content = String::from_utf8_lossy(&raw).into_owned();
    let entry = parse_desktop_entry(&content);
    Some((content, entry))
}

pub fn autostart_enabled(path: &Path, executable_path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some((_content, entry)) = read_desktop(path) else {
        return false;
    };
    if autostart_disabled(&entry) {
        return false;
    }
    let exec_line = entry.get("Exec").cloned().unwrap_or_default();
    let exec_arg = desktop_exec_arg(&executable_path.to_string_lossy());
    exec_line.contains(&exec_arg)
}

pub fn refresh_autostart(path: &Path, executable_path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some((content, entry)) = read_desktop(path) else {
        return false;
    };
    if entry.get("Name").map(String::as_str) != Some(AUTOSTART_NAME) {
        return false;
    }
    if autostart_disabled(&entry) {
        return false;
    }
    let desired = autostart_content(executable_path);
    if content == desired {
        return true;
    }
    set_autostart(path, true, executable_path).is_ok()
}

// --------------------------------------------------------------------------
// Locale

pub fn locale_is_russian(env: &HashMap<String, String>) -> bool {
    for key in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LC_CTYPE", "LANG"] {
        if let Some(value) = env.get(key) {
            if !value.is_empty() {
                return value.to_lowercase().starts_with("ru");
            }
        }
    }
    false
}

// --------------------------------------------------------------------------
// Single instance lock / IPC paths

pub const INSTANCE_DIR_NAME: &str = "health-widget";

pub fn lock_directory(env: &HashMap<String, String>) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    if let Some(runtime) = env.get("XDG_RUNTIME_DIR") {
        if runtime.starts_with('/') {
            let path = Path::new(runtime);
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.is_dir()
                    && meta.uid() == uid
                    && meta.permissions().mode() & 0o7777 == 0o700
                {
                    return path.join(INSTANCE_DIR_NAME);
                }
            }
        }
    }
    home_dir(env).join(".cache").join(INSTANCE_DIR_NAME)
}

fn check_instance_parent(parent: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(parent)?;
    if !meta.file_type().is_dir()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.permissions().mode() & 0o022 != 0
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "instance parent directory must be owned and not writable by group or others",
        ));
    }
    Ok(())
}

fn ensure_instance_parent(parent: &Path) -> std::io::Result<()> {
    match check_instance_parent(parent) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(parent) {
            Ok(()) => {
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
                check_instance_parent(parent)
            }
            Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {
                check_instance_parent(parent)
            }
            Err(create_err) => Err(create_err),
        },
        Err(err) => Err(err),
    }
}

pub fn prepare_instance_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "instance directory has no parent",
            )
        })?;
    ensure_instance_parent(parent)?;
    match fs::create_dir(dir) {
        Ok(()) => {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.permissions().mode() & 0o7777 != 0o700
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "instance directory must be a private directory owned by the current user",
        ));
    }
    Ok(())
}

pub fn remove_stale_socket(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::FileTypeExt;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(path),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "refusing to remove non-socket path",
        )),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = COUNTER.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "health-widget-test-{}-{}-{}",
                std::process::id(),
                id,
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn sensor(key: &str, name: &str, label: &str, temp: Option<f64>) -> Sensor {
        Sensor {
            key: key.to_string(),
            name: name.to_string(),
            label: label.to_string(),
            path: PathBuf::from("/sys/fake"),
            temp,
        }
    }

    #[test]
    fn formatting_and_validation() {
        assert_eq!(parse_hex_color("#AbC123", "#000000"), "#abc123");
        assert_eq!(parse_hex_color("#abc", "#000000"), "#000000");
        assert_eq!(hex_to_rgb("#102030"), (16, 32, 48));
        assert_eq!(format_temperature(None), "--");
        assert_eq!(format_temperature(Some(45.6)), "46°C");
        assert_eq!(
            format_ram_available(Some(4096.0), RamUnit::Mb, true),
            "4096Mb"
        );
        assert_eq!(
            format_ram_available(Some(4096.0), RamUnit::Gb, true),
            "4.0Gb"
        );
        assert_eq!(
            format_ram_available(Some(5120.0), RamUnit::Gb, true),
            "5.0Gb"
        );
        assert_eq!(
            format_ram_available(Some(4096.4), RamUnit::Mb, false),
            "4096"
        );
        assert_eq!(
            format_ram_available(Some(2560.0), RamUnit::Gb, false),
            "2.5"
        );
        assert_eq!(format_ram_available(None, RamUnit::Mb, true), "--");
        assert_eq!(format_ram_available(None, RamUnit::Gb, false), "--");
        assert_eq!(RamUnit::parse(" MB "), Some(RamUnit::Mb));
        assert_eq!(RamUnit::parse("gb"), Some(RamUnit::Gb));
        assert_eq!(RamUnit::parse("tb"), None);
        assert_eq!(
            parse_ram_available_mib("MemTotal: 16384 kB\nMemFree: 1024 kB\nMemAvailable: 8192 kB\n"),
            Some(8.0)
        );
        assert_eq!(
            parse_ram_available_mib("MemFree: 2048 kB\n"),
            Some(2.0)
        );
        assert_eq!(
            parse_ram_available_mib("MemAvailable: bad kB\nMemFree: 2048 kB\n"),
            Some(2.0)
        );
        assert_eq!(parse_ram_available_mib("MemTotal: 16384 kB\n"), None);
        assert_eq!(parse_ram_available_mib(""), None);
        assert_eq!(millidegrees(Some("45000")), Some(45.0));
        assert_eq!(millidegrees(Some("-5000")), Some(-5.0));
        assert_eq!(millidegrees(Some("-40000")), Some(-40.0));
        for raw in [
            Some("0"), Some("127000"), Some("255000"), Some("-127000"), Some("-41000"),
            Some("999000"), Some("150000"), Some("abc"), Some(""), None,
        ] {
            assert_eq!(millidegrees(raw), None, "{:?}", raw);
        }
    }

    #[test]
    fn config_validation() {
        let bad = serde_json::json!({
            "widgets": [{
                "type": "temperature",
                "sensor": "  ",
                "threshold": "abc",
                "font_size": null,
                "normal_color": "bad",
                "alert_color": "#ABCDEF",
                "position": "custom",
                "x": "x",
                "y": 1e300,
            }],
        });
        let cfg = normalize_config(&bad);
        assert_eq!(cfg.widgets.len(), 1);
        let w = &cfg.widgets[0];
        assert_eq!(w.sensor, "auto");
        assert_eq!(w.threshold, 80.0);
        assert_eq!(w.font_size, 12);
        assert_eq!(w.normal_color, "#ffffff");
        assert_eq!(w.alert_color, "#abcdef");
        assert_eq!(w.x, None);

        let good = serde_json::json!({
            "widgets": [{
                "type": "temperature",
                "threshold": "65,5",
                "font_size": "16",
                "normal_color": "#112233",
                "alert_color": "#FF0000",
                "position": "custom",
                "x": 10.0,
                "y": 20,
            }],
        });
        let cfg = normalize_config(&good);
        let w = &cfg.widgets[0];
        assert_eq!(w.threshold, 65.5);
        assert_eq!(w.font_size, 16);
        assert_eq!(w.custom_position(), Some((10, 20)));

        let bad_types = serde_json::json!({
            "widgets": [{
                "type": "temperature",
                "threshold": true,
                "font_size": [],
                "x": 10,
                "y": null,
            }],
        });
        let cfg = normalize_config(&bad_types);
        let w = &cfg.widgets[0];
        assert_eq!(w.threshold, 80.0);
        assert_eq!(w.font_size, 12);
        assert_eq!(w.custom_position(), None);
    }

    #[test]
    fn config_defaults_and_missing_widgets() {
        let cfg = Config::default();
        assert_eq!(cfg.widgets, vec![WidgetConfig::temperature_default()]);
        assert!(!cfg.grouped);
        assert!(!cfg.move_locked);
        let w = &cfg.widgets[0];
        assert_eq!(w.kind, WidgetType::Temperature);
        assert_eq!(w.sensor, "auto");
        assert_eq!(w.threshold, 80.0);
        assert_eq!(w.normal_color, "#ffffff");
        assert_eq!(w.alert_color, "#ff6b6b");
        assert_eq!(w.font_size, 12);
        assert_eq!((w.x, w.y), (None, None));

        let load = WidgetConfig::load_default();
        assert_eq!(load.kind, WidgetType::Load);
        assert_eq!(load.sensor, "auto");
        assert_eq!(load.threshold, 100.0);
        assert_eq!(load.normal_color, "#ffffff");
        assert_eq!(load.alert_color, "#ff6b6b");
        assert_eq!(load.font_size, 12);
        assert_eq!((load.x, load.y), (None, None));

        assert_eq!(normalize_config(&serde_json::json!({})), Config::default());
        assert_eq!(
            normalize_config(&serde_json::json!({"widgets": "nope"})),
            Config::default()
        );
        assert_eq!(
            normalize_config(&serde_json::json!({"widgets": null})),
            Config::default()
        );
        assert_eq!(normalize_config(&serde_json::json!([])), Config::default());

        let empty = normalize_config(&serde_json::json!({"widgets": []}));
        assert!(empty.widgets.is_empty());
        assert!(!empty.grouped);
        assert!(!empty.move_locked);
    }

    #[test]
    fn config_old_flat_format_is_ignored() {
        let old = serde_json::json!({
            "sensor": "coretemp:Package",
            "threshold": 65.5,
            "normal_color": "#000000",
            "alert_color": "#111111",
            "font_size": 20,
            "custom_x": 12,
            "custom_y": 34,
        });
        assert_eq!(normalize_config(&old), Config::default());
    }

    #[test]
    fn config_skips_unknown_duplicates_and_non_objects() {
        let data = serde_json::json!({
            "widgets": [
                "text",
                42,
                null,
                {"type": 1},
                {"type": "unknown"},
                {"type": "temperature", "threshold": 70},
                {"type": "temperature", "threshold": 90},
                {"type": "load", "threshold": 50},
                {"type": "load", "threshold": 10},
            ],
        });
        let cfg = normalize_config(&data);
        assert_eq!(cfg.widgets.len(), 2);
        assert_eq!(cfg.widgets[0].kind, WidgetType::Temperature);
        assert_eq!(cfg.widgets[0].threshold, 70.0);
        assert_eq!(cfg.widgets[1].kind, WidgetType::Load);
        assert_eq!(cfg.widgets[1].threshold, 50.0);
    }

    #[test]
    fn config_custom_text_widgets_allow_multiple_and_validate_text() {
        let data = serde_json::json!({
            "widgets": [
                {"type": "custom", "text": "CPU", "normal_color": "#112233", "font_size": 20},
                {"type": "custom", "text": "", "normal_color": "bad", "font_size": 7},
                {"type": "custom", "text": "a".repeat(21), "x": 1, "y": 2},
                {"type": "custom", "text": "a".repeat(20), "x": 3},
            ],
        });
        let cfg = normalize_config(&data);
        assert_eq!(cfg.widgets.len(), 4);
        assert!(cfg.widgets.iter().all(|w| w.kind == WidgetType::Custom));
        assert_eq!(cfg.widgets[0].text, "CPU");
        assert_eq!(cfg.widgets[0].normal_color, "#112233");
        assert_eq!(cfg.widgets[0].font_size, 20);
        assert_eq!(cfg.widgets[1].text, "-");
        assert_eq!(cfg.widgets[1].normal_color, "#ffffff");
        assert_eq!(cfg.widgets[1].font_size, 12);
        assert_eq!(cfg.widgets[2].text, "-");
        assert_eq!(cfg.widgets[2].custom_position(), Some((1, 2)));
        assert_eq!(cfg.widgets[3].text, "a".repeat(20));
        assert_eq!(cfg.widgets[3].custom_position(), None);

        let tmp = TempDir::new();
        let path = tmp.path().join("nested/config.json");
        let mut saved = Config::default();
        saved.widgets = vec![WidgetConfig::custom_default()];
        saved.widgets[0].text = "Привет".to_string();
        save_config(&path, &saved).unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let keys: HashSet<&str> = json["widgets"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            HashSet::from(["type", "normal_color", "font_size", "text"])
        );
        assert_eq!(json["widgets"][0]["type"], "custom");
        assert_eq!(json["widgets"][0]["text"], "Привет");
        assert_eq!(load_config(&path), saved);
    }

    #[test]
    fn config_independent_field_fallbacks() {
        let data = serde_json::json!({
            "widgets": [
                {
                    "type": "temperature",
                    "sensor": "  coretemp:Package  ",
                    "threshold": 115.0,
                    "normal_color": "#112233",
                    "alert_color": "#FF0000",
                    "font_size": 24,
                    "x": 5,
                    "y": 6,
                },
                {
                    "type": "load",
                    "sensor": "cpu2",
                    "threshold": 0.0,
                    "normal_color": "bad",
                    "alert_color": 123,
                    "font_size": 7,
                    "x": 7,
                },
            ],
        });
        let cfg = normalize_config(&data);
        assert_eq!(cfg.widgets.len(), 2);
        let temp = &cfg.widgets[0];
        assert_eq!(temp.sensor, "coretemp:Package");
        assert_eq!(temp.threshold, 115.0);
        assert_eq!(temp.normal_color, "#112233");
        assert_eq!(temp.alert_color, "#ff0000");
        assert_eq!(temp.font_size, 24);
        assert_eq!(temp.custom_position(), Some((5, 6)));

        let load = &cfg.widgets[1];
        assert_eq!(load.sensor, "cpu2");
        assert_eq!(load.threshold, 0.0);
        assert_eq!(load.normal_color, "#ffffff");
        assert_eq!(load.alert_color, "#ff6b6b");
        assert_eq!(load.font_size, 12);
        assert_eq!(load.custom_position(), None);

        let bad = serde_json::json!({
            "widgets": [
                {"type": "temperature", "sensor": "x".repeat(1000), "threshold": 116, "font_size": 25},
                {"type": "load", "sensor": "cpu00", "threshold": -0.1, "font_size": 7},
            ],
        });
        let cfg = normalize_config(&bad);
        assert_eq!(cfg.widgets[0], WidgetConfig::temperature_default());
        assert_eq!(cfg.widgets[1], WidgetConfig::load_default());

        let nan_like = serde_json::json!({
            "widgets": [
                {"type": "temperature", "threshold": "NaN"},
                {"type": "load", "threshold": "inf", "normal_color": true, "alert_color": null, "font_size": false},
            ],
        });
        let cfg = normalize_config(&nan_like);
        assert_eq!(cfg.widgets[0], WidgetConfig::temperature_default());
        assert_eq!(cfg.widgets[1], WidgetConfig::load_default());

        // Valid fields are kept even when other fields fail.
        let mixed = serde_json::json!({
            "widgets": [{
                "type": "load",
                "threshold": 42.5,
                "normal_color": "#00ff00",
                "alert_color": "oops",
                "font_size": 15,
            }],
        });
        let cfg = normalize_config(&mixed);
        let load = &cfg.widgets[0];
        assert_eq!(load.threshold, 42.5);
        assert_eq!(load.normal_color, "#00ff00");
        assert_eq!(load.alert_color, "#ff6b6b");
        assert_eq!(load.font_size, 15);
    }

    #[test]
    fn config_alert_enabled_is_optional_and_serialized() {
        assert!(WidgetConfig::temperature_default().alert_enabled);
        assert!(WidgetConfig::load_default().alert_enabled);
        assert!(!WidgetConfig::ram_default().alert_enabled);
        assert!(!WidgetConfig::custom_default().alert_enabled);

        let cfg = normalize_config(&serde_json::json!({
            "widgets": [
                {"type": "temperature", "alert_enabled": false},
                {"type": "load", "alert_enabled": "no"},
                {"type": "ram", "alert_enabled": true, "threshold": 512},
            ],
        }));
        assert!(!cfg.widgets[0].alert_enabled);
        assert!(cfg.widgets[1].alert_enabled);
        assert!(cfg.widgets[2].alert_enabled);
        assert_eq!(cfg.widgets[2].threshold, 512.0);

        let tmp = TempDir::new();
        let path = tmp.path().join("nested/config.json");
        let mut saved = Config::default();
        saved.widgets[0].alert_enabled = false;
        save_config(&path, &saved).unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["widgets"][0]["alert_enabled"], false);
        assert_eq!(load_config(&path), saved);
    }

    #[test]
    fn config_coordinates_require_valid_pair() {
        let only_x = serde_json::json!({"widgets": [{"type": "temperature", "x": 10}]});
        assert_eq!(normalize_config(&only_x).widgets[0].custom_position(), None);
        let only_y = serde_json::json!({"widgets": [{"type": "temperature", "y": 20}]});
        assert_eq!(normalize_config(&only_y).widgets[0].custom_position(), None);
        let out_of_range = serde_json::json!({"widgets": [{"type": "temperature", "x": 100_001, "y": 20}]});
        assert_eq!(normalize_config(&out_of_range).widgets[0].custom_position(), None);
        let boundary = serde_json::json!({
            "widgets": [{"type": "load", "x": -100_000, "y": 100_000}],
        });
        assert_eq!(normalize_config(&boundary).widgets[0].custom_position(), Some((-100_000, 100_000)));
        let strings = serde_json::json!({
            "widgets": [{"type": "load", "x": "10", "y": 20.0}],
        });
        assert_eq!(normalize_config(&strings).widgets[0].custom_position(), Some((10, 20)));
        let bad_type = serde_json::json!({
            "widgets": [{"type": "load", "x": true, "y": 20}],
        });
        assert_eq!(normalize_config(&bad_type).widgets[0].custom_position(), None);
    }

    #[test]
    fn config_flags_only_accept_bools() {
        let flags = normalize_config(&serde_json::json!({
            "widgets": [],
            "grouped": true,
            "move_locked": true,
        }));
        assert!(flags.grouped);
        assert!(flags.move_locked);

        let bad = normalize_config(&serde_json::json!({
            "widgets": [],
            "grouped": "true",
            "move_locked": 1,
        }));
        assert!(!bad.grouped);
        assert!(!bad.move_locked);

        let one = normalize_config(&serde_json::json!({
            "widgets": [],
            "grouped": true,
            "move_locked": null,
        }));
        assert!(one.grouped);
        assert!(!one.move_locked);
    }

    #[test]
    fn config_language_is_optional_and_validated() {
        let none = normalize_config(&serde_json::json!({"widgets": []}));
        assert_eq!(none.language, None);
        let ru = normalize_config(&serde_json::json!({"widgets": [], "language": "ru"}));
        assert_eq!(ru.language.as_deref(), Some("ru"));
        let en = normalize_config(&serde_json::json!({"widgets": [], "language": "en"}));
        assert_eq!(en.language.as_deref(), Some("en"));
        let bad = normalize_config(&serde_json::json!({"widgets": [], "language": "de"}));
        assert_eq!(bad.language, None);
        let bad_type = normalize_config(&serde_json::json!({"widgets": [], "language": 1}));
        assert_eq!(bad_type.language, None);

        let tmp = TempDir::new();
        let path = tmp.path().join("nested/config.json");
        let mut cfg = Config::default();
        cfg.language = Some("en".to_string());
        save_config(&path, &cfg).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let json: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["language"], "en");
        assert_eq!(load_config(&path), cfg);

        cfg.language = None;
        save_config(&path, &cfg).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("language"));
    }

    #[test]
    fn config_load_save_and_oversize() {
        let tmp = TempDir::new();
        let path = tmp.path().join("nested/config.json");
        assert_eq!(load_config(&path), Config::default());

        let mut cfg = Config::default();
        cfg.grouped = true;
        cfg.move_locked = true;
        cfg.widgets[0].threshold = 70.0;
        cfg.widgets[0].sensor = "coretemp:Package".to_string();
        cfg.widgets[0].x = Some(12);
        cfg.widgets[0].y = Some(34);
        let mut load = WidgetConfig::load_default();
        load.sensor = "cpu3".to_string();
        load.threshold = 55.5;
        load.normal_color = "#abcdef".to_string();
        load.alert_color = "#123456".to_string();
        load.font_size = 18;
        cfg.widgets.push(load);

        save_config(&path, &cfg).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.ends_with('\n'));
        let json: Value = serde_json::from_str(&raw).unwrap();
        let top = json.as_object().unwrap();
        let keys: HashSet<&str> = top.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            HashSet::from(["widgets", "grouped", "move_locked"])
        );
        assert!(!raw.contains("custom_x"));
        assert!(!raw.contains("custom_y"));
        assert!(!raw.contains("position"));
        let widgets = json["widgets"].as_array().unwrap();
        assert_eq!(widgets.len(), 2);
        let temp_keys: HashSet<&str> = widgets[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            temp_keys,
            HashSet::from([
                "type", "sensor", "threshold", "normal_color", "alert_color", "alert_enabled",
                "font_size", "x", "y",
            ])
        );
        assert_eq!(widgets[0]["type"], "temperature");
        let load_keys: HashSet<&str> = widgets[1]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            load_keys,
            HashSet::from([
                "type", "sensor", "threshold", "normal_color", "alert_color", "alert_enabled",
                "font_size",
            ])
        );
        assert_eq!(widgets[1]["type"], "load");
        assert_eq!(widgets[1]["sensor"], "cpu3");
        assert!(!raw.contains("null"));
        assert_eq!(load_config(&path), cfg);

        let mut load_only = Config::default();
        let mut load = WidgetConfig::load_default();
        load.sensor = "cpu5".to_string();
        load.x = Some(1);
        load.y = Some(2);
        load_only.widgets = vec![load];
        save_config(&path, &load_only).unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let object = json["widgets"][0].as_object().unwrap();
        assert_eq!(object["sensor"], "cpu5");
        assert_eq!(object["x"], 1);
        assert_eq!(object["y"], 2);

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        write(&path, &"x".repeat(MAX_CONFIG_BYTES + 10));
        assert_eq!(load_config(&path), Config::default());
        write(&path, "{not json");
        assert_eq!(load_config(&path), Config::default());
        write(&path, "[]");
        assert_eq!(load_config(&path), Config::default());
        write(&path, &format!("{}1{}", "[".repeat(20000), "]".repeat(20000)));
        assert_eq!(load_config(&path), Config::default());
        let huge = serde_json::json!({
            "widgets": [{"type": "temperature", "sensor": "x".repeat(1000), "x": 1_000_000_000, "y": 10}],
        });
        let cfg = normalize_config(&huge);
        assert_eq!(cfg.widgets[0].sensor, "auto");
        assert_eq!(cfg.widgets[0].custom_position(), None);
    }

    #[test]
    fn paths_respect_xdg_rules() {
        let tmp = TempDir::new();
        let home = tmp.path().to_string_lossy().into_owned();
        let mut env = HashMap::new();
        env.insert("HOME".to_string(), home.clone());
        env.insert("XDG_CONFIG_HOME".to_string(), "relative/xdg".to_string());
        env.insert(
            "HEALTH_WIDGET_CONFIG".to_string(),
            "relative.json".to_string(),
        );
        let paths = AppPaths::new(Path::new("/tmp/binary"), &env);
        let expected = std::env::current_dir().unwrap().join("relative.json");
        assert_eq!(paths.config_path, expected);
        assert_eq!(
            paths.autostart_path,
            tmp.path()
                .join(".config/autostart/health-widget.desktop")
        );

        let mut env2 = HashMap::new();
        env2.insert("HOME".to_string(), home);
        env2.insert(
            "XDG_CONFIG_HOME".to_string(),
            tmp.path().join("xdg").to_string_lossy().into_owned(),
        );
        let paths2 = AppPaths::new(Path::new("/tmp/binary"), &env2);
        assert_eq!(
            paths2.config_path,
            tmp.path().join("xdg/health-widget/config.json")
        );
    }

    fn create_sensor_tree(root: &Path) {
        write(&root.join("class/hwmon/hwmon0/name"), "coretemp\n");
        write(&root.join("class/hwmon/hwmon0/temp1_label"), "Package id 0\n");
        write(&root.join("class/hwmon/hwmon0/temp1_input"), "45000\n");
        write(&root.join("class/hwmon/hwmon0/temp2_label"), "Core 0\n");
        write(&root.join("class/hwmon/hwmon0/temp2_input"), "42000\n");
        write(&root.join("class/hwmon/hwmon1/name"), "nvme\n");
        write(&root.join("class/hwmon/hwmon1/temp1_label"), "Composite\n");
        write(&root.join("class/hwmon/hwmon1/temp1_input"), "30000\n");
        write(
            &root.join("class/thermal/thermal_zone0/type"),
            "x86_pkg_temp\n",
        );
        write(&root.join("class/thermal/thermal_zone0/temp"), "45000\n");
    }

    #[test]
    fn sensors_scan_dedup_and_priority() {
        let tmp = TempDir::new();
        create_sensor_tree(tmp.path());
        let sensors = list_sensors(tmp.path());
        let keys: Vec<&str> = sensors.iter().map(|s| s.key.as_str()).collect();
        assert!(keys.contains(&"coretemp:Package id 0"));
        assert!(keys.contains(&"nvme:Composite"));
        assert!(!keys.contains(&"thermal:x86_pkg_temp"));
        let unique: HashSet<&str> = keys.iter().copied().collect();
        assert_eq!(unique.len(), keys.len());

        let list = vec![
            sensor("thermal:gpu", "thermal", "gpu", Some(40.0)),
            sensor("thermal:big0", "thermal", "big0", Some(55.0)),
        ];
        assert_eq!(auto_sensor_key(&list).as_deref(), Some("thermal:big0"));

        let list = vec![
            sensor("coretemp:Package", "coretemp", "Package id 0", None),
            sensor("k10temp:Tctl", "k10temp", "Tctl", Some(65.0)),
            sensor("k10temp:Tdie", "k10temp", "Tdie", Some(60.0)),
        ];
        assert_eq!(auto_sensor_key(&list).as_deref(), Some("k10temp:Tdie"));

        let list = vec![
            sensor("nvme:Composite", "nvme", "Composite", Some(40.0)),
            sensor("thermal:cpu", "thermal", "cpu", Some(55.0)),
        ];
        assert_eq!(auto_sensor_key(&list).as_deref(), Some("thermal:cpu"));

        let list = vec![
            sensor("gpu:edge", "gpu", "edge", Some(150.0)),
            sensor("disk:temp", "disk", "temp", Some(40.0)),
        ];
        assert_eq!(auto_sensor_key(&list).as_deref(), Some("disk:temp"));

        let invalid_only = vec![
            sensor("coretemp:Package", "coretemp", "Package id 0", Some(15.0)),
            sensor("thermal:cpu", "thermal", "cpu", Some(125.0)),
        ];
        assert_eq!(auto_sensor_key(&invalid_only), None);
        let none_only = vec![sensor(
            "coretemp:Package",
            "coretemp",
            "Package id 0",
            None,
        )];
        assert_eq!(auto_sensor_key(&none_only), None);
    }

    #[test]
    fn sensor_reader_fallback_recovery_and_backoff() {
        let tmp = TempDir::new();
        let root = tmp.path();
        write(&root.join("class/hwmon/hwmon0/name"), "coretemp\n");
        write(&root.join("class/hwmon/hwmon0/temp1_label"), "Package id 0\n");
        write(&root.join("class/hwmon/hwmon0/temp1_input"), "0\n");
        write(&root.join("class/hwmon/hwmon1/name"), "k10temp\n");
        write(&root.join("class/hwmon/hwmon1/temp1_label"), "Tctl\n");
        write(&root.join("class/hwmon/hwmon1/temp1_input"), "60000\n");

        let mut reader = SensorReader::new(root.to_path_buf(), 5.0);
        let selected = "coretemp:Package id 0";
        let (temp, sensor) = reader.read_temperature(selected, 100.0);
        assert_eq!(temp, Some(60.0));
        assert_eq!(sensor.unwrap().key, "k10temp:Tctl");
        let (temp, _) = reader.read_temperature(selected, 101.0);
        assert_eq!(temp, Some(60.0));

        write(&root.join("class/hwmon/hwmon0/temp1_input"), "45000\n");
        let (temp, _) = reader.read_temperature(selected, 102.0);
        assert_eq!(temp, Some(60.0));
        let (temp, sensor) = reader.read_temperature(selected, 106.0);
        assert_eq!(temp, Some(45.0));
        assert_eq!(sensor.unwrap().key, selected);
    }

    #[test]
    fn instance_directory_is_private() {
        let tmp = TempDir::new();
        let dir = tmp.path().join("runtime/health-widget");
        prepare_instance_dir(&dir).unwrap();
        assert_eq!(
            fs::metadata(tmp.path().join("runtime"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o7777,
            0o700
        );
        prepare_instance_dir(&dir).unwrap();

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let err = prepare_instance_dir(&dir).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o7777,
            0o755
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o770)).unwrap();
        assert_eq!(
            prepare_instance_dir(&dir).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o1700)).unwrap();
        assert_eq!(
            prepare_instance_dir(&dir).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );

        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            prepare_instance_dir(&link).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(!target.join("health-widget").exists());

        let symlink_parent = tmp.path().join("symlink-parent");
        std::os::unix::fs::symlink(&target, &symlink_parent).unwrap();
        assert_eq!(
            prepare_instance_dir(&symlink_parent.join("health-widget"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(!target.join("health-widget").exists());

        let file = tmp.path().join("file");
        write(&file, "x");
        assert_eq!(
            prepare_instance_dir(&file).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn lock_directory_uses_private_subdirectory() {
        let tmp = TempDir::new();
        let runtime = tmp.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let mut env = HashMap::new();
        env.insert("HOME".to_string(), tmp.path().display().to_string());
        env.insert("XDG_RUNTIME_DIR".to_string(), runtime.display().to_string());
        assert_eq!(lock_directory(&env), runtime.join("health-widget"));

        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            lock_directory(&env),
            tmp.path().join(".cache/health-widget")
        );

        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let link = tmp.path().join("runtime-link");
        std::os::unix::fs::symlink(&runtime, &link).unwrap();
        env.insert("XDG_RUNTIME_DIR".to_string(), link.display().to_string());
        assert_eq!(
            lock_directory(&env),
            tmp.path().join(".cache/health-widget")
        );
    }

    #[test]
    fn stale_socket_removal_only_unlinks_sockets() {
        let tmp = TempDir::new();
        let socket = tmp.path().join("instance.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        drop(listener);
        remove_stale_socket(&socket).unwrap();
        assert!(!socket.exists());
        remove_stale_socket(&socket).unwrap();

        let file = tmp.path().join("file");
        write(&file, "keep");
        assert_eq!(
            remove_stale_socket(&file).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");

        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(
            remove_stale_socket(&link).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(fs::symlink_metadata(&link).is_ok());

        let dangling = tmp.path().join("dangling");
        std::os::unix::fs::symlink(tmp.path().join("missing"), &dangling).unwrap();
        assert_eq!(
            remove_stale_socket(&dangling).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(fs::symlink_metadata(&dangling).is_ok());

        let dir = tmp.path().join("dir");
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            remove_stale_socket(&dir).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert!(dir.is_dir());
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
    }

    #[test]
    fn atomic_write_preserves_existing_parent_permissions() {
        let tmp = TempDir::new();
        let shared = tmp.path().join("shared");
        fs::create_dir_all(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
        atomic_write(&shared.join("config.json"), b"{}\n", 0o600).unwrap();
        assert_eq!(
            fs::metadata(&shared).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(shared.join("config.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn atomic_write_allows_group_writable_private_group_parent() {
        let tmp = TempDir::new();
        let shared = tmp.path().join("group");
        fs::create_dir_all(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o775)).unwrap();
        atomic_write(&shared.join("config.json"), b"{}\n", 0o600).unwrap();
        assert_eq!(
            fs::metadata(shared.join("config.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn atomic_write_rejects_writable_parent() {
        let tmp = TempDir::new();
        let shared = tmp.path().join("open");
        fs::create_dir_all(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(atomic_write(&shared.join("config.json"), b"{}\n", 0o600).is_err());
        assert_eq!(
            fs::metadata(&shared).unwrap().permissions().mode() & 0o777,
            0o777
        );
    }

    #[test]
    fn sensor_reader_auto_rescans_at_interval() {
        let tmp = TempDir::new();
        let root = tmp.path();
        write(&root.join("class/hwmon/hwmon0/name"), "coretemp\n");
        write(&root.join("class/hwmon/hwmon0/temp1_label"), "Package id 0\n");
        write(&root.join("class/hwmon/hwmon0/temp1_input"), "0\n");
        write(&root.join("class/hwmon/hwmon1/name"), "nvme\n");
        write(&root.join("class/hwmon/hwmon1/temp1_label"), "Composite\n");
        write(&root.join("class/hwmon/hwmon1/temp1_input"), "30000\n");

        let mut reader = SensorReader::new(root.to_path_buf(), 5.0);
        let (temp, sensor) = reader.read_temperature("auto", 100.0);
        assert_eq!(temp, Some(30.0));
        assert_eq!(sensor.unwrap().key, "nvme:Composite");

        write(&root.join("class/hwmon/hwmon0/temp1_input"), "45000\n");
        let (temp, sensor) = reader.read_temperature("auto", 102.0);
        assert_eq!(temp, Some(30.0));
        assert_eq!(sensor.unwrap().key, "nvme:Composite");
        let (temp, sensor) = reader.read_temperature("auto", 106.0);
        assert_eq!(temp, Some(45.0));
        assert_eq!(sensor.unwrap().key, "coretemp:Package id 0");
    }

    #[test]
    fn sensor_reader_invalid_without_valid_returns_none() {
        let tmp = TempDir::new();
        let root = tmp.path();
        write(&root.join("class/hwmon/hwmon0/name"), "coretemp\n");
        write(&root.join("class/hwmon/hwmon0/temp1_label"), "Package id 0\n");
        write(&root.join("class/hwmon/hwmon0/temp1_input"), "0\n");
        let mut reader = SensorReader::new(root.to_path_buf(), 5.0);
        let (temp, sensor) = reader.read_temperature("coretemp:Package id 0", 100.0);
        assert_eq!(temp, None);
        assert!(sensor.is_none());
    }

    #[test]
    fn sensor_reader_switches_immediately_when_cached_sensor_invalid() {
        let tmp = TempDir::new();
        let root = tmp.path();
        write(&root.join("class/hwmon/hwmon0/name"), "coretemp\n");
        write(&root.join("class/hwmon/hwmon0/temp1_label"), "Package id 0\n");
        write(&root.join("class/hwmon/hwmon0/temp1_input"), "45000\n");
        write(&root.join("class/hwmon/hwmon1/name"), "k10temp\n");
        write(&root.join("class/hwmon/hwmon1/temp1_label"), "Tctl\n");
        write(&root.join("class/hwmon/hwmon1/temp1_input"), "60000\n");

        let selected = "coretemp:Package id 0";
        let mut reader = SensorReader::new(root.to_path_buf(), 5.0);
        let (temp, sensor) = reader.read_temperature(selected, 100.0);
        assert_eq!(temp, Some(45.0));
        assert_eq!(sensor.unwrap().key, selected);

        write(&root.join("class/hwmon/hwmon0/temp1_input"), "0\n");
        let (temp, sensor) = reader.read_temperature(selected, 101.0);
        assert_eq!(temp, Some(60.0));
        assert_eq!(sensor.unwrap().key, "k10temp:Tctl");

        write(&root.join("class/hwmon/hwmon0/temp1_input"), "45000\n");
        let mut auto = SensorReader::new(root.to_path_buf(), 5.0);
        let (temp, sensor) = auto.read_temperature("auto", 200.0);
        assert_eq!(temp, Some(45.0));
        assert_eq!(sensor.unwrap().key, selected);

        write(&root.join("class/hwmon/hwmon0/temp1_input"), "0\n");
        let (temp, sensor) = auto.read_temperature("auto", 201.0);
        assert_eq!(temp, Some(60.0));
        assert_eq!(sensor.unwrap().key, "k10temp:Tctl");
    }

    #[test]
    fn geometry_clamps_monitors() {
        let monitor = (0, 0, 1000, 800);
        assert_eq!(initial_position(100, 20, monitor), (450, 776));
        assert_eq!(initial_position(100, 900, monitor), (450, 0));
        assert_eq!(clamp_rect(-10, 90, 50, 20, (0, 0, 100, 100)), (0, 80));
        let monitors = [(0, 0, 1000, 800), (1000, 0, 1000, 800)];
        assert_eq!(clamp_to_monitors(1500, 100, 100, 50, &monitors), (1500, 100));
        assert_eq!(clamp_to_monitors(920, 100, 100, 50, &monitors), (900, 100));
        assert_eq!(clamp_to_monitors(1500, 790, 100, 50, &monitors), (1500, 750));
        assert!(monitor_containing(1500, 100, &monitors).is_some());
    }

    #[test]
    fn autostart_escaping_toggle_and_refresh() {
        let tmp = TempDir::new();
        let script = tmp.path().join("my \"dir\" $x %s `q` \\ stuff/widget");
        write(&script, "x");
        let desktop = tmp.path().join("autostart/health-widget.desktop");
        let real = fs::canonicalize(&script).unwrap();

        set_autostart(&desktop, true, &real).unwrap();
        let content = fs::read_to_string(&desktop).unwrap();
        assert!(content.contains("Version=1.0"));
        let exec_line = content.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert!(exec_line.contains("\\\""));
        assert!(exec_line.contains("\\$"));
        assert!(exec_line.contains("\\`"));
        assert!(exec_line.contains("%%"));
        assert!(autostart_enabled(&desktop, &real));
        assert_eq!(
            fs::metadata(&desktop).unwrap().permissions().mode() & 0o777,
            0o644
        );

        set_autostart(&desktop, false, &real).unwrap();
        assert!(!desktop.exists());
        assert!(!autostart_enabled(&desktop, &real));
    }

    #[test]
    fn autostart_respects_disabled_and_moved_binary() {
        let tmp = TempDir::new();
        let old = tmp.path().join("old/widget");
        let new = tmp.path().join("new/widget");
        write(&old, "x");
        write(&new, "x");
        let old = fs::canonicalize(old).unwrap();
        let new = fs::canonicalize(new).unwrap();
        let desktop = tmp.path().join("autostart/health-widget.desktop");
        set_autostart(&desktop, true, &old).unwrap();
        assert!(autostart_enabled(&desktop, &old));
        assert!(!autostart_enabled(&desktop, &new));
        assert!(refresh_autostart(&desktop, &new));
        assert!(autostart_enabled(&desktop, &new));

        let content = fs::read_to_string(&desktop).unwrap();
        write(
            &desktop,
            &content.replace(
                "X-GNOME-Autostart-enabled=true",
                "X-GNOME-Autostart-enabled=false",
            ),
        );
        assert!(!autostart_enabled(&desktop, &new));
        assert!(!refresh_autostart(&desktop, &new));
        write(
            &desktop,
            &content.replace("Terminal=false", "Hidden=true"),
        );
        assert!(!autostart_enabled(&desktop, &new));
        let arg = desktop_exec_arg("/tmp/a\nb\rc");
        assert!(!arg.contains('\n'));
        assert!(!arg.contains('\r'));
    }

    #[test]
    fn config_ram_defaults_validation_and_serialization() {
        let cfg = normalize_config(&serde_json::json!({
            "widgets": [
                {
                    "type": "ram",
                    "sensor": "auto",
                    "threshold": "512,5",
                    "alert_color": "#ff0000",
                    "alert_enabled": true,
                    "text": "ignored",
                    "normal_color": "#ABCDEF",
                    "font_size": 18,
                    "unit": "GB",
                    "show_unit": false,
                    "x": 10,
                    "y": 20,
                },
                {"type": "ram", "font_size": 25},
            ],
        }));
        assert_eq!(cfg.widgets.len(), 1);
        let ram = &cfg.widgets[0];
        assert_eq!(ram.kind, WidgetType::Ram);
        assert_eq!(ram.normal_color, "#abcdef");
        assert_eq!(ram.font_size, 18);
        assert_eq!(ram.ram_unit, RamUnit::Gb);
        assert!(!ram.ram_show_unit);
        assert_eq!(ram.custom_position(), Some((10, 20)));
        assert_eq!(ram.sensor, "");
        assert_eq!(ram.threshold, 512.5);
        assert_eq!(ram.alert_color, "#ff0000");
        assert!(ram.alert_enabled);
        assert_eq!(ram.text, "");

        let bad = normalize_config(&serde_json::json!({
            "widgets": [{
                "type": "ram",
                "threshold": -1,
                "alert_color": "nope",
                "alert_enabled": "yes",
                "normal_color": "nope",
                "font_size": 200,
                "unit": "tb",
                "show_unit": "no",
            }],
        }));
        assert_eq!(bad.widgets[0], WidgetConfig::ram_default());
        let too_high = normalize_config(&serde_json::json!({
            "widgets": [{"type": "ram", "threshold": RAM_THRESHOLD_MAX + 1.0}],
        }));
        assert_eq!(too_high.widgets[0].threshold, DEFAULT_RAM_THRESHOLD);

        let tmp = TempDir::new();
        let path = tmp.path().join("nested/config.json");
        let mut saved = Config::default();
        saved.widgets = vec![WidgetConfig::ram_default()];
        save_config(&path, &saved).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let json: Value = serde_json::from_str(&raw).unwrap();
        let keys: HashSet<&str> = json["widgets"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            HashSet::from([
                "type", "threshold", "normal_color", "alert_color", "alert_enabled",
                "font_size", "unit", "show_unit",
            ])
        );
        assert_eq!(json["widgets"][0]["type"], "ram");
        assert_eq!(json["widgets"][0]["threshold"], 1000.0);
        assert_eq!(json["widgets"][0]["normal_color"], "#ffffff");
        assert_eq!(json["widgets"][0]["alert_color"], "#ff6b6b");
        assert_eq!(json["widgets"][0]["alert_enabled"], false);
        assert_eq!(json["widgets"][0]["font_size"], 12);
        assert_eq!(json["widgets"][0]["unit"], "mb");
        assert_eq!(json["widgets"][0]["show_unit"], true);
        assert_eq!(load_config(&path), saved);

        let mut gb = Config::default();
        let mut ram = WidgetConfig::ram_default();
        ram.ram_unit = RamUnit::Gb;
        ram.ram_show_unit = false;
        ram.threshold = 2048.5;
        ram.alert_color = "#00ff00".to_string();
        ram.alert_enabled = true;
        gb.widgets = vec![ram];
        let roundtrip = normalize_config(&serde_json::to_value(&gb).unwrap());
        assert_eq!(roundtrip, gb);
    }

    #[test]
    fn load_format_and_threshold_comparison() {
        assert_eq!(format_load(None), "--");
        assert_eq!(format_load(Some(0.0)), "0%");
        assert_eq!(format_load(Some(42.4)), "42%");
        assert_eq!(format_load(Some(42.6)), "43%");
        assert_eq!(format_load(Some(100.0)), "100%");

        assert!(threshold_reached(80.0, 80.0));
        assert!(threshold_reached(80.1, 80.0));
        assert!(!threshold_reached(79.999, 80.0));
        assert!(threshold_reached(0.0, 0.0));
        assert!(!threshold_reached(-0.1, 0.0));
        assert!(threshold_reached(100.0, 100.0));
        assert!(!threshold_reached(99.9, 100.0));

        assert!(threshold_below(999.0, 1000.0));
        assert!(threshold_below(0.0, 1000.0));
        assert!(!threshold_below(1000.0, 1000.0));
        assert!(!threshold_below(1000.1, 1000.0));
    }

    #[test]
    fn parse_proc_stat_cpu_counts_and_errors() {
        let (total, idle) = parse_proc_stat_cpu("cpu 10 20 300 40 50 60 70 80 999 888").unwrap();
        assert_eq!(total, 630);
        assert_eq!(idle, 90);

        // without iowait and with fewer than 8 fields
        let (total, idle) = parse_proc_stat_cpu("cpu  1 2 3 4").unwrap();
        assert_eq!(total, 10);
        assert_eq!(idle, 4);

        // cpu0 is not the aggregate cpu line
        assert_eq!(parse_proc_stat_cpu("cpu0 1 2 3 4"), None);
        assert_eq!(
            parse_proc_stat_cpu("cpu0 1 2 3 4\ncpu 10 20 30 40 50\n"),
            Some((150, 90))
        );
        assert_eq!(parse_proc_stat_cpu("intr 1 2 3 4"), None);
        assert_eq!(parse_proc_stat_cpu(""), None);
        assert_eq!(parse_proc_stat_cpu("cpu 1 2 3"), None);
        assert_eq!(parse_proc_stat_cpu("cpu a 2 3 4"), None);
        assert_eq!(parse_proc_stat_cpu("cpu 1 2 3 4 5x"), None);
    }

    #[test]
    fn load_reader_first_sample_and_percentages() {
        let mut reader = LoadReader::new();
        let base = "cpu0 1 2 3 4\ncpu 100 0 0 100\n";
        assert_eq!(reader.update_from_str(base), None);
        assert_eq!(reader.update_from_str("cpu 100 0 0 200"), Some(0.0));
        assert_eq!(reader.update_from_str("cpu 200 0 0 200"), Some(100.0));
        assert_eq!(reader.update_from_str("cpu 300 0 0 300"), Some(50.0));
        assert_eq!(
            reader.update_from_str("cpu0 1 2 3 4\ncpu 400 0 0 400\n"),
            Some(50.0)
        );
    }

    #[test]
    fn load_reader_errors_and_zero_delta_reset_base() {
        let mut reader = LoadReader::new();
        assert_eq!(reader.update_from_str("cpu 100 0 0 100"), None);
        assert_eq!(reader.update_from_str("garbage"), None);
        // Base was reset, so this is a fresh first sample.
        assert_eq!(reader.update_from_str("cpu 200 0 0 200"), None);
        assert_eq!(reader.update_from_str("cpu 300 0 0 300"), Some(50.0));

        // Zero delta resets base as well.
        assert_eq!(reader.update_from_str("cpu 300 0 0 300"), None);
        assert_eq!(reader.update_from_str("cpu 400 0 0 400"), None);
        assert_eq!(reader.update_from_str("cpu 500 0 0 500"), Some(50.0));

        // Decreasing total counters reset the base.
        assert_eq!(reader.update_from_str("cpu 50 0 0 50"), None);
        assert_eq!(reader.update_from_str("cpu 150 0 0 150"), None);
        assert_eq!(reader.update_from_str("cpu 250 0 0 250"), Some(50.0));
    }

    #[test]
    fn load_reader_read_from_paths() {
        let tmp = TempDir::new();
        let path = tmp.path().join("stat");
        write(&path, "cpu 100 0 0 100\n");
        let mut reader = LoadReader::new();
        assert_eq!(reader.read_from(&path), None);
        write(&path, "cpu 300 0 0 300\n");
        assert_eq!(reader.read_from(&path), Some(50.0));

        // Missing path resets the base.
        assert_eq!(reader.read_from(&tmp.path().join("missing")), None);
        write(&path, "cpu 400 0 0 400\n");
        assert_eq!(reader.read_from(&path), None);
        write(&path, "cpu 500 0 0 500\n");
        assert_eq!(reader.read_from(&path), Some(50.0));
    }

    #[test]
    fn load_sensor_validation_and_listing() {
        assert_eq!(normalize_load_sensor("auto"), Some("auto".to_string()));
        assert_eq!(normalize_load_sensor(" cpu12 "), Some("cpu12".to_string()));
        assert_eq!(normalize_load_sensor("cpu0"), Some("cpu0".to_string()));
        for bad in ["", "cpu", "cpu00", "cpu-1", "cpu1x", "core0", "CPU0"] {
            assert_eq!(normalize_load_sensor(bad), None, "{bad:?}");
        }

        let keys = list_load_sensors_from_str(
            "cpu 1 2 3 4\ncpu10 1 2 3 4\ncpu2 1 2 3 4\nintr 0\ncpu2 1 2 3 4\n",
        );
        assert_eq!(keys, vec!["auto", "cpu2", "cpu10"]);
        assert_eq!(
            list_load_sensors_from_str("cpu0 1 2 3 4\n"),
            vec!["cpu0"]
        );
        assert!(list_load_sensors_from_str("intr 0\n").is_empty());
    }

    #[test]
    fn load_reader_selects_aggregate_or_core() {
        let first = concat!(
            "cpu 100 0 0 100\n",
            "cpu0 50 0 0 50\n",
            "cpu1 80 0 0 20\n",
        );
        let second = concat!(
            "cpu 300 0 0 100\n",
            "cpu0 100 0 0 50\n",
            "cpu1 180 0 0 20\n",
        );
        let mut reader = LoadReader::new();
        assert_eq!(reader.update_from_str_for(first, "auto"), None);
        assert_eq!(reader.update_from_str(second), Some(100.0));

        // Switching sensor starts a fresh baseline.
        assert_eq!(reader.update_from_str_for(first, "cpu0"), None);
        assert_eq!(reader.update_from_str(second), Some(100.0));

        assert_eq!(reader.update_from_str_for(first, "cpu1"), None);
        assert_eq!(reader.update_from_str(second), Some(100.0));
        let third = concat!(
            "cpu 500 0 0 150\n",
            "cpu0 200 0 0 200\n",
            "cpu1 230 0 0 70\n",
        );
        assert_eq!(reader.update_from_str(third), Some(50.0));

        // Missing selected core yields no value and resets the baseline.
        assert_eq!(reader.update_from_str_for("cpu 500 0 0 500\n", "cpu1"), None);
        assert_eq!(reader.update_from_str_for(third, "cpu1"), None);
        assert_eq!(reader.update_from_str("cpu1 280 0 0 120\n"), Some(50.0));

        // Invalid stored sensor falls back to the aggregate line.
        let mut fallback = LoadReader::new();
        assert!(fallback.set_sensor("bad"));
        assert_eq!(fallback.current_sensor(), "auto");
    }

    #[test]
    fn group_delta_clamps_and_preserves_offsets() {
        let monitor = (0, 0, 1000, 800);
        let rects = [(100, 100, 100, 50), (300, 300, 100, 50)];
        let monitors = [monitor];

        assert_eq!(clamp_group_delta(&rects, &monitors, 50, 20), (50, 20));

        // Right and bottom edges stop the whole group without changing offsets.
        let (dx, dy) = clamp_group_delta(&rects, &monitors, 900, 900);
        assert_eq!((dx, dy), (600, 450));
        let moved: Vec<(i32, i32)> = rects
            .iter()
            .map(|&(x, y, _, _)| (x + dx, y + dy))
            .collect();
        assert_eq!(moved, vec![(700, 550), (900, 750)]);
        assert_eq!(moved[1].0 - moved[0].0, 200);
        assert_eq!(moved[1].1 - moved[0].1, 200);

        // Left and top edges stop the group too.
        let (dx, dy) = clamp_group_delta(&rects, &monitors, -900, -900);
        assert_eq!((dx, dy), (-100, -100));

        // Empty inputs.
        assert_eq!(clamp_group_delta(&[], &monitors, 12, -7), (12, -7));
        assert_eq!(
            clamp_group_delta(&[(10, 20, 5, 5)], &[], -20, 5),
            (-10, 5)
        );
        assert_eq!(
            clamp_group_delta(&[(10, 20, 5, 5)], &[], 20, 5),
            (20, 5)
        );
    }

    #[test]
    fn group_delta_handles_multiple_monitors() {
        let monitors = [(0, 0, 1000, 800), (1000, 0, 1000, 900)];
        let rects = [(900, 100, 100, 50), (1500, 100, 100, 50)];
        assert_eq!(clamp_group_delta(&rects, &monitors, 50, 0), (0, 0));
        assert_eq!(clamp_group_delta(&rects, &monitors, 0, 900), (0, 650));
        let (dx, _) = clamp_group_delta(&rects, &monitors, -900, 0);
        assert_eq!(dx, -500);
        assert_eq!(rects[0].0 + dx, 400);
        assert_eq!(rects[1].0 + dx, 1000);
    }

    fn net_dev_line(iface: &str, rx: u64, tx: u64) -> String {
        format!(
            "{iface}: {rx} 0 0 0 0 0 0 0 {tx} 0 0 0 0 0 0 0\n"
        )
    }

    #[test]
    fn network_interfaces_list_and_default() {
        let tmp = TempDir::new();
        let net = tmp.path().join("net");
        fs::create_dir_all(net.join("lo")).unwrap();
        fs::create_dir_all(net.join("wlan0/wireless")).unwrap();
        fs::create_dir_all(net.join("eth0/device")).unwrap();
        fs::create_dir_all(net.join("docker0")).unwrap();
        write(&net.join("lo/operstate"), "up\n");
        write(&net.join("wlan0/operstate"), "up\n");
        write(&net.join("eth0/operstate"), "up\n");
        write(&net.join("docker0/operstate"), "down\n");

        let route = tmp.path().join("route");
        write(
            &route,
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
             eth0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
             wlan0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
             docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n",
        );
        assert_eq!(default_route_interface(&fs::read_to_string(&route).unwrap()).as_deref(), Some("wlan0"));
        let interfaces = list_network_interfaces_in(&net, &route);
        assert_eq!(
            interfaces
                .iter()
                .map(|i| (i.name.as_str(), i.kind, i.active))
                .collect::<Vec<_>>(),
            vec![
                ("wlan0", InterfaceKind::Wifi, true),
                ("eth0", InterfaceKind::Wired, false),
                ("docker0", InterfaceKind::Other, false),
            ]
        );

        // Without a route table, active interfaces are detected from operstate.
        let fallback = list_network_interfaces_in(&net, &tmp.path().join("missing-route"));
        assert_eq!(
            fallback
                .iter()
                .map(|i| (i.name.as_str(), i.active))
                .collect::<Vec<_>>(),
            vec![("eth0", true), ("wlan0", true), ("docker0", false)]
        );

        let empty = list_network_interfaces_in(&tmp.path().join("missing-net"), &route);
        assert!(empty.is_empty());
    }

    #[test]
    fn network_normalize_and_parsers() {
        assert_eq!(
            normalize_network_interface("  wlan0  "),
            Some("wlan0".to_string())
        );
        for bad in ["", "  ", "bad/name", "bad:name", "with space", &"a".repeat(65)] {
            assert_eq!(normalize_network_interface(bad), None, "{bad:?}");
        }
        assert_eq!(ArrowStyle::parse("triangle"), Some(ArrowStyle::Triangle));
        assert_eq!(ArrowStyle::parse("bold"), Some(ArrowStyle::Bold));
        assert_eq!(ArrowStyle::parse("weird"), None);
        for style in [
            ArrowStyle::Classic,
            ArrowStyle::Triangle,
            ArrowStyle::Double,
            ArrowStyle::Outline,
            ArrowStyle::Bold,
        ] {
            assert_eq!(ArrowStyle::parse(style.as_str()), Some(style));
            assert_eq!(style.pair(), format!("{} {}", style.down(), style.up()));
        }
    }

    #[test]
    fn network_counters_and_reader() {
        let content = format!(
            "Inter-|   Receive\n face |bytes packets\n{}",
            net_dev_line("wlan0", 1000, 2000)
        );
        assert_eq!(parse_net_dev_counters(&content, "wlan0"), Some((1000, 2000)));
        assert_eq!(parse_net_dev_counters(&content, "eth0"), None);
        assert_eq!(
            parse_net_dev_counters("wlan0: 1 2 3\n", "wlan0"),
            None
        );

        let mut reader = NetworkReader::new();
        assert!(reader.set_interface("wlan0"));
        let mut line = net_dev_line("wlan0", 1000, 2000);
        assert_eq!(reader.update_from_str_for(&line, "wlan0", 0.0), None);
        line = net_dev_line("wlan0", 1250, 2875);
        assert_eq!(
            reader.update_from_str_for(&line, "wlan0", 1.0),
            Some((2000.0, 7000.0))
        );
        assert_eq!(
            reader.update_from_str_for(&line, "wlan0", 2.0),
            Some((0.0, 0.0))
        );

        // Interface change resets the baseline.
        let eth = net_dev_line("eth0", 500, 600);
        assert_eq!(reader.update_from_str_for(&eth, "eth0", 3.0), None);
        assert_eq!(
            reader.update_from_str_for(&net_dev_line("eth0", 1500, 2600), "eth0", 4.0),
            Some((8000.0, 16000.0))
        );

        // Counter decrease resets the baseline.
        assert_eq!(
            reader.update_from_str_for(&net_dev_line("eth0", 100, 100), "eth0", 5.0),
            None
        );
        assert_eq!(
            reader.update_from_str_for(&net_dev_line("eth0", 1100, 2100), "eth0", 6.0),
            Some((8000.0, 16000.0))
        );

        // Missing interface resets, then starts a new baseline.
        assert_eq!(reader.update_from_str_for(&line, "wlan0", 7.0), None);
        assert_eq!(
            reader.update_from_str_for(&net_dev_line("wlan0", 2000, 4125), "wlan0", 8.0),
            Some((6000.0, 10000.0))
        );

        let tmp = TempDir::new();
        let path = tmp.path().join("dev");
        write(&path, &format!("{}", net_dev_line("wlan0", 100, 200)));
        let mut file_reader = NetworkReader::new();
        assert_eq!(file_reader.read_from(&path, "wlan0", 1.0), None);
        write(&path, &format!("{}", net_dev_line("wlan0", 350, 1075)));
        assert_eq!(
            file_reader.read_from(&path, "wlan0", 2.0),
            Some((2000.0, 7000.0))
        );
        assert_eq!(
            file_reader.read_from(&tmp.path().join("missing"), "wlan0", 3.0),
            None
        );
        let mut iface_reader = NetworkReader::new();
        assert!(iface_reader.set_interface("wlan0"));
        assert!(!iface_reader.set_interface("wlan0"));
        assert!(iface_reader.set_interface("eth0"));
    }

    #[test]
    fn network_formatting_and_arrows() {
        let rates = Some((2_000_000.0, 7_000_000.0));
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbit, true, true, ArrowStyle::Classic),
            "↓ 2.00 Mbit/s ↑ 7.00 Mbit/s"
        );
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbit, true, false, ArrowStyle::Triangle),
            "2.00 Mbit/s 7.00 Mbit/s"
        );
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbit, false, true, ArrowStyle::Classic),
            "↓ 2.00 ↑ 7.00"
        );
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbit, false, false, ArrowStyle::Classic),
            "2.00 7.00"
        );
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbyte, true, true, ArrowStyle::Classic),
            "↓ 0.25 MB/s ↑ 0.88 MB/s"
        );
        assert_eq!(
            format_network_speed(rates, NetworkUnit::Mbyte, false, false, ArrowStyle::Classic),
            "0.25 0.88"
        );
        assert_eq!(
            format_network_speed(None, NetworkUnit::Mbyte, true, true, ArrowStyle::Classic),
            "--"
        );
        for (style, down, up) in [
            (ArrowStyle::Classic, "↓", "↑"),
            (ArrowStyle::Triangle, "▼", "▲"),
            (ArrowStyle::Double, "⇓", "⇑"),
            (ArrowStyle::Outline, "⇩", "⇧"),
            (ArrowStyle::Bold, "⬇", "⬆"),
        ] {
            assert_eq!(
                format_network_speed(rates, NetworkUnit::Mbit, true, true, style),
                format!("{} 2.00 Mbit/s {} 7.00 Mbit/s", down, up)
            );
        }
        assert_eq!(
            format_network_speed(Some((0.0, 0.0)), NetworkUnit::Mbit, true, true, ArrowStyle::Classic),
            "↓ 0.00 Mbit/s ↑ 0.00 Mbit/s"
        );
        assert_eq!(
            format_network_speed(None, NetworkUnit::Mbit, true, true, ArrowStyle::Classic),
            "--"
        );
    }

    #[test]
    fn network_config_defaults_validation_and_serialization() {
        let default = WidgetConfig::network_default();
        assert_eq!(default.kind, WidgetType::Network);
        assert!(default.network_show_unit);
        assert!(default.network_arrows);
        assert_eq!(default.network_arrow_style, ArrowStyle::Classic);
        assert_eq!(default.normal_color, "#ffffff");
        assert_eq!(default.font_size, 12);
        assert!(!default.alert_enabled);
        assert_eq!(default.network_interface, default_network_interface());
        assert_eq!(default.network_unit, NetworkUnit::Mbit);
        assert_eq!(Config::default().widgets.len(), 1);
        assert_eq!(Config::default().widgets[0].kind, WidgetType::Temperature);

        let data = serde_json::json!({
            "widgets": [{
                "type": "network",
                "interface": "  wlan0 ",
                "unit": "mbyte",
                "show_unit": false,
                "arrows": false,
                "arrow_style": "triangle",
                "normal_color": "#112233",
                "font_size": "16",
                "threshold": 50,
                "alert_color": "#ff0000",
                "alert_enabled": true,
                "text": "ignored",
                "sensor": "auto",
                "x": 10,
                "y": 20,
            }],
        });
        let cfg = normalize_config(&data);
        assert_eq!(cfg.widgets.len(), 1);
        let w = &cfg.widgets[0];
        assert_eq!(w.kind, WidgetType::Network);
        assert_eq!(w.network_interface, "wlan0");
        assert_eq!(w.network_unit, NetworkUnit::Mbyte);
        assert!(!w.network_show_unit);
        assert!(!w.network_arrows);
        assert_eq!(w.network_arrow_style, ArrowStyle::Triangle);
        assert_eq!(w.normal_color, "#112233");
        assert_eq!(w.font_size, 16);
        assert_eq!(w.threshold, 0.0);
        assert!(!w.alert_enabled);
        assert!(w.text.is_empty());
        assert!(w.sensor.is_empty());
        assert_eq!(w.custom_position(), Some((10, 20)));

        let invalid = serde_json::json!({
            "widgets": [{
                "type": "network",
                "interface": "bad/name",
                "unit": "gbit",
                "show_unit": "yes",
                "arrows": "yes",
                "arrow_style": "weird",
                "normal_color": "bad",
                "font_size": 99,
            }],
        });
        let cfg = normalize_config(&invalid);
        let w = &cfg.widgets[0];
        assert_eq!(w.network_interface, default_network_interface());
        assert_eq!(w.network_unit, NetworkUnit::Mbit);
        assert!(w.network_show_unit);
        assert!(w.network_arrows);
        assert_eq!(w.network_arrow_style, ArrowStyle::Classic);
        assert_eq!(w.normal_color, "#ffffff");
        assert_eq!(w.font_size, 12);

        let duplicates = serde_json::json!({
            "widgets": [
                {"type": "network", "show_unit": false},
                {"type": "network", "show_unit": true},
                {"type": "temperature"},
            ],
        });
        let cfg = normalize_config(&duplicates);
        assert_eq!(cfg.widgets.len(), 2);
        assert_eq!(cfg.widgets[0].kind, WidgetType::Network);
        assert!(!cfg.widgets[0].network_show_unit);
        assert_eq!(cfg.widgets[1].kind, WidgetType::Temperature);

        let tmp = TempDir::new();
        let path = tmp.path().join("config.json");
        let mut saved = Config::default();
        saved.widgets = vec![WidgetConfig::network_default()];
        saved.widgets[0].network_interface = "wlan0".to_string();
        saved.widgets[0].network_unit = NetworkUnit::Mbyte;
        saved.widgets[0].network_show_unit = false;
        saved.widgets[0].network_arrows = false;
        saved.widgets[0].network_arrow_style = ArrowStyle::Bold;
        saved.widgets[0].normal_color = "#123456".to_string();
        saved.widgets[0].font_size = 18;
        saved.widgets[0].x = Some(5);
        saved.widgets[0].y = Some(6);
        save_config(&path, &saved).unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let keys: HashSet<&str> = json["widgets"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            HashSet::from([
                "type",
                "normal_color",
                "font_size",
                "interface",
                "unit",
                "show_unit",
                "arrows",
                "arrow_style",
                "x",
                "y",
            ])
        );
        assert_eq!(json["widgets"][0]["type"], "network");
        assert_eq!(load_config(&path), saved);
        let roundtrip = normalize_config(&serde_json::to_value(&saved).unwrap());
        assert_eq!(roundtrip, saved);
    }

    #[test]
    fn locale_detection() {
        let mut env = HashMap::new();
        env.insert("LANG".to_string(), "C.UTF-8".to_string());
        assert!(!locale_is_russian(&env));
        env.insert("LANG".to_string(), "ru_RU.UTF-8".to_string());
        assert!(locale_is_russian(&env));
        env.insert("LANGUAGE".to_string(), "ru:en".to_string());
        env.insert("LANG".to_string(), "POSIX".to_string());
        assert!(locale_is_russian(&env));
        env.clear();
        env.insert("LANG".to_string(), "POSIX".to_string());
        env.insert("LANGUAGE".to_string(), "ru:en".to_string());
        // LANGUAGE takes precedence only after LC_ALL/LC_MESSAGES, before LC_CTYPE/LANG.
        assert!(locale_is_russian(&env));
    }
}
