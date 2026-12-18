// SPDX-License-Identifier: MIT
//! Minimal system health widget for Linux (X11 / XWayland).

mod core;
mod gfx;

use crate::core::{
    AppPaths, Config, LoadReader, NetworkReader, Rect, Sensor, SensorReader, WidgetConfig,
    WidgetType,
};
use crate::gfx::{Canvas, Color, FontKind, Fonts};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::wrapper::ConnectionExt as WrapperExt;
use x11rb::protocol::randr::ConnectionExt as RandrExt;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ButtonPressEvent, ButtonReleaseEvent, ClientMessageEvent, ConfigureNotifyEvent,
    ConfigureWindowAux, ConnectionExt, CreateGCAux, CreateWindowAux, EventMask, GrabMode,
    ImageFormat, KeyPressEvent, MotionNotifyEvent, PropMode, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

const SHIFT_MASK: u16 = 1 << 0;
const CONTROL_MASK: u16 = 1 << 2;
const NUM_LOCK_MASK: u16 = 1 << 4;

const KEY_ESCAPE: u32 = 0xff1b;
const KEY_RETURN: u32 = 0xff0d;
const KEY_KP_ENTER: u32 = 0xff8d;
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_TAB: u32 = 0xff09;
const KEY_DELETE: u32 = 0xffff;
const KEY_UP: u32 = 0xff52;
const KEY_DOWN: u32 = 0xff54;
const KEY_MENU: u32 = 0xff67;

// --------------------------------------------------------------------------
// Localization

struct Strings {
    ru: &'static str,
    en: &'static str,
}

macro_rules! strings {
    ($($key:ident => ($ru:expr, $en:expr)),* $(,)?) => {
        $(const $key: Strings = Strings { ru: $ru, en: $en };)*
    };
}

strings! {
    APP_TITLE => ("Health Widget", "Health Widget"),
    SETTINGS_TITLE => ("Настройки — Health Widget", "Settings — Health Widget"),
    SETTINGS_HEADER => ("Настройки", "Settings"),
    WIDGETS_LABEL => ("Виджеты", "Widgets"),
    ADD_BUTTON => ("Добавить", "Add"),
    GROUP_MENU => ("Сгруппировать", "Group"),
    LOCK_MOVE_MENU => ("Заблокировать перемещение", "Lock movement"),
    HIDE_BUTTON => ("Скрыть", "Hide"),
    SHOW_BUTTON => ("Отобразить", "Show"),
    TEMP_WIDGET_NAME => ("Температура процессора", "CPU temperature"),
    LOAD_WIDGET_NAME => ("Нагрузка процессора", "CPU load"),
    RAM_WIDGET_NAME => ("Остаток ОЗУ", "Free RAM"),
    NETWORK_WIDGET_NAME => ("Скорость сети", "Network speed"),
    CUSTOM_WIDGET_NAME => ("Свой текст", "Custom text"),
    CUSTOM_TEXT_LABEL => ("Текст (1–20)", "Text (1–20)"),
    INVALID_CUSTOM_TEXT => (
        "Текст должен содержать от 1 до 20 символов — оставлено прежнее значение.",
        "Text must contain 1 to 20 characters — previous value kept."
    ),
    SENSOR_LABEL => ("Датчик", "Sensor"),
    LOAD_AVERAGE_OPTION => ("Среднее (все ядра)", "Average (all cores)"),
    LOAD_CORE_WORD => ("Ядро", "Core"),
    FONT_LABEL => ("Размер шрифта, px (8–24)", "Font size, px (8–24)"),
    NORMAL_COLOR_LABEL => ("Обычный цвет", "Normal color"),
    VIEW_CARD => ("Вид", "Appearance"),
    RAM_UNIT_LABEL => ("Единицы измерения", "Units of measurement"),
    RAM_MB_OPTION => ("Mb", "Mb"),
    RAM_GB_OPTION => ("Gb", "Gb"),
    RAM_SHOW_UNIT_LABEL => ("Показывать единицы измерения", "Show units of measurement"),
    NETWORK_INTERFACE_LABEL => ("Интерфейс", "Interface"),
    NETWORK_UNIT_LABEL => ("Единицы измерения", "Units of measurement"),
    NETWORK_MBIT_OPTION => ("Mbit/s", "Mbit/s"),
    NETWORK_MBYTE_OPTION => ("MB/s", "MB/s"),
    NETWORK_SHOW_UNIT_LABEL => (
        "Показывать единицы измерения",
        "Show units of measurement"
    ),
    NETWORK_ARROWS_LABEL => ("Показывать стрелки", "Show arrows"),
    NETWORK_ARROW_STYLE_LABEL => ("Вид стрелок", "Arrow style"),
    NETWORK_NO_INTERFACES => ("Нет доступных интерфейсов", "No available interfaces"),
    NETWORK_INTERFACE_WIFI => ("Wi-Fi", "Wi-Fi"),
    NETWORK_INTERFACE_WIRED => ("Проводной", "Wired"),
    NETWORK_INTERFACE_OTHER => ("Сеть", "Network"),
    THRESHOLD_LABEL => ("Порог, °C (30–115)", "Threshold, °C (30–115)"),
    LOAD_THRESHOLD_LABEL => ("Порог, % (0–100)", "Threshold, % (0–100)"),
    RAM_THRESHOLD_LABEL => (
        "Предупреждать, если осталось меньше, МБ",
        "Warn when free is below, MB"
    ),
    ALERT_COLOR_LABEL => ("Цвет при превышении", "Alert color"),
    RAM_ALERT_COLOR_LABEL => ("Цвет при снижении", "Low memory color"),
    ALERT_CARD => ("Тревога", "Alert"),
    ALERT_OFF_STATUS => ("выключена", "off"),
    ALERT_OFF_HINT => (
        "Порог и цвет не применяются.",
        "Threshold and color are not applied."
    ),
    AUTOSTART_LABEL => ("Автозапуск", "Autostart"),
    AUTO_OPTION => ("Авто", "Auto"),
    EMPTY_SETTINGS_HINT => (
        "Добавьте датчик кнопкой «+»",
        "Add a sensor with “+”"
    ),
    INVALID_THRESHOLD => (
        "Порог должен быть в диапазоне 30–115 °C — оставлено прежнее значение.",
        "Threshold must be between 30 and 115 °C — previous value kept."
    ),
    INVALID_LOAD_THRESHOLD => (
        "Порог нагрузки должен быть в диапазоне 0–100% — оставлено прежнее значение.",
        "Load threshold must be between 0 and 100% — previous value kept."
    ),
    INVALID_RAM_THRESHOLD => (
        "Порог ОЗУ должен быть в диапазоне 0–1048576 МБ — оставлено прежнее значение.",
        "RAM threshold must be between 0 and 1048576 MB — previous value kept."
    ),
    INVALID_FONT => (
        "Размер шрифта должен быть целым числом 8–24 px — оставлено прежнее значение.",
        "Font size must be an integer between 8 and 24 px — previous value kept."
    ),
    SAVE_ERROR => (
        "Не удалось сохранить настройки: {error}",
        "Could not save settings: {error}"
    ),
    AUTOSTART_ERROR => (
        "Не удалось изменить автозапуск: {error}",
        "Could not change autostart: {error}"
    ),
    CHOOSE_NORMAL_COLOR => ("Выберите обычный цвет", "Choose normal color"),
    CHOOSE_ALERT_COLOR => ("Выберите цвет предупреждения", "Choose alert color"),
    OK => ("ОК", "OK"),
    CANCEL => ("Отмена", "Cancel"),
    NO_DISPLAY => (
        "не удалось подключиться к графическому дисплею",
        "could not connect to a graphical display"
    ),
    REQUIRES_X11 => (
        "требуется X11 или XWayland (запустите с DISPLAY для XWayland)",
        "X11 or XWayland is required (set DISPLAY for XWayland)"
    ),
    ALREADY_RUNNING => ("виджет уже запущен", "widget is already running"),
    LOCK_ERROR => (
        "не удалось создать lock-файл экземпляра",
        "cannot create instance lock file"
    ),
    FONTS_ERROR => (
        "не удалось найти системные шрифты",
        "could not load system fonts"
    ),
}

fn tr(russian: bool, s: Strings) -> &'static str {
    if russian { s.ru } else { s.en }
}

// --------------------------------------------------------------------------
// Palette and UI state

const SETTINGS_W: u32 = 660;
const SETTINGS_H: u32 = 724;
const SIDEBAR_X: i32 = 24;
const SIDEBAR_Y: i32 = 68;
const SIDEBAR_W: i32 = 296;
const SIDEBAR_H: i32 = 494;
const LIST_X: i32 = 36;
const LIST_Y: i32 = 120;
const LIST_W: i32 = 272;
const ADD_BUTTON_RECT: Rect = (202, 80, 98, 32);
const LIST_ROW_BODY_H: i32 = ADD_BUTTON_RECT.3;
const LIST_ROW_H: i32 = LIST_ROW_BODY_H + 6;
const LIST_VISIBLE_ROWS: usize = 11;
const PANEL_X: i32 = 340;
const PANEL_W: i32 = 296;
const FIELD_X: i32 = PANEL_X + 24;
const FIELD_W: i32 = 248;
const FIELD_H: i32 = 42;
const FOOTER_CY: i32 = 680;
const FOOTER_DIVIDER_Y: i32 = 648;
const WIDGET_FIELD_Y: i32 = 138;
const WIDGET_FONT_Y: i32 = 208;
const WIDGET_NORMAL_Y: i32 = 288;
const ALERT_CARD_Y: i32 = 358;
const RAM_ALERT_CARD_Y: i32 = 396;
const ALERT_THRESHOLD_OFFSET: i32 = 76;
const ALERT_COLOR_LABEL_OFFSET: i32 = 136;
const ALERT_COLOR_FIELD_OFFSET: i32 = 148;
const RAM_SHOW_Y: i32 = 354;
const RAM_UNIT_Y: i32 = 138;
const RAM_VIEW_CARD_H: i32 = 314;
const NETWORK_INTERFACE_Y: i32 = 138;
const NETWORK_UNIT_Y: i32 = 364;
const NETWORK_SHOW_UNIT_Y: i32 = 434;
const NETWORK_ARROWS_Y: i32 = 470;
const NETWORK_ARROW_STYLE_Y: i32 = 514;
const NETWORK_VIEW_CARD_H: i32 = 502;
const ARROW_STYLES: [core::ArrowStyle; 5] = [
    core::ArrowStyle::Classic,
    core::ArrowStyle::Triangle,
    core::ArrowStyle::Double,
    core::ArrowStyle::Outline,
    core::ArrowStyle::Bold,
];

const PALETTE: [&str; 16] = [
    "#ffffff", "#000000", "#ff3b30", "#ff9500", "#ffcc00", "#34c759", "#00c7be", "#007aff",
    "#5856d6", "#af52de", "#ff2d55", "#a2845e", "#64748b", "#e2e8f0", "#1e293b", "#d70015",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Threshold,
    Font,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitKind {
    SelectWidget(usize),
    DeleteWidget(usize),
    AddWidget,
    Sensor,
    Unit,
    ShowUnits,
    NetworkInterface,
    NetworkUnit,
    ArrowsEnabled,
    ArrowStyle,
    Font,
    Threshold,
    Text,
    NormalColor,
    AlertColor,
    AlertEnabled,
    Autostart,
    Language,
    Grouped,
    MoveLocked,
    Hide,
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    rect: Rect,
    kind: HitKind,
}

impl Hit {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (rx, ry, rw, rh) = self.rect;
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    }
}

#[derive(Clone, Debug)]
struct WidgetState {
    kind: WidgetType,
    win: u32,
    gc: u32,
    depth: u8,
    argb: bool,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    last_value: Option<f64>,
    last_network_rates: Option<(f64, f64)>,
    last_text: String,
    alert: bool,
    focused: bool,
    dragging: bool,
    drag_moved: bool,
    drag_start: (i32, i32),
    drag_offset: (i32, i32),
    drag_target: (i32, i32),
    drag_monitors: Vec<Rect>,
    buffer: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct ListDrag {
    index: usize,
    target: usize,
    scroll: usize,
}

struct SettingsState {
    win: u32,
    gc: u32,
    depth: u8,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    buffer: Vec<u8>,
    pixels: Vec<u8>,
    cfg: Config,
    sensors: Vec<Sensor>,
    load_sensors: Vec<String>,
    network_interfaces: Vec<core::NetworkInterface>,
    selected: Option<usize>,
    list_scroll: usize,
    threshold_text: String,
    font_text: String,
    text_text: String,
    threshold_invalid: bool,
    font_invalid: bool,
    text_invalid: bool,
    save_error: Option<String>,
    autostart_error: Option<String>,
    active: Option<Field>,
    select_all: bool,
    list_drag: Option<ListDrag>,
    hover: Option<HitKind>,
    hits: Vec<Hit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropdownMode {
    Sensor,
    RamUnit,
    NetworkInterface,
    NetworkUnit,
    ArrowStyle,
    AddWidget,
}

struct DropdownState {
    win: u32,
    gc: u32,
    width: u32,
    height: u32,
    mode: DropdownMode,
    options: Vec<(String, String)>,
    selected: String,
    scroll: usize,
    hover: Option<usize>,
    buffer: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorTarget {
    Normal,
    Alert,
}

#[derive(Clone, Debug)]
enum DialogHitAction {
    Swatch(String),
    Ok,
    Cancel,
}

#[derive(Clone, Debug)]
struct DialogHit {
    rect: Rect,
    action: DialogHitAction,
}

struct ColorDialogState {
    win: u32,
    gc: u32,
    width: u32,
    height: u32,
    buffer: Vec<u8>,
    target: ColorTarget,
    hex: String,
    select_all: bool,
    hits: Vec<DialogHit>,
}

struct PendingIpc {
    stream: UnixStream,
    buf: [u8; 64],
    len: usize,
    deadline: f64,
}

// --------------------------------------------------------------------------
// X11 application

struct Atoms {
    wm_protocols: Atom,
    wm_delete: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
    net_wm_pid: Atom,
    net_wm_window_type: Atom,
    net_wm_window_type_dock: Atom,
    net_wm_state: Atom,
    net_wm_state_above: Atom,
    net_wm_state_skip_taskbar: Atom,
    net_wm_state_skip_pager: Atom,
    wm_transient_for: Atom,
    motif_hints: Atom,
    wm_class: Atom,
    wm_name: Atom,
    wm_normal_hints: Atom,
    wm_size_hints: Atom,
    net_wm_allowed_actions: Atom,
    net_wm_action_move: Atom,
    net_wm_action_minimize: Atom,
    net_wm_action_close: Atom,
    net_workarea: Atom,
    net_active_window: Atom,
}

struct App {
    conn: RustConnection,
    root: u32,
    root_visual: u32,
    root_depth: u8,
    root_colormap: u32,
    argb_visual: Option<u32>,
    argb_colormap: Option<u32>,
    use_argb: bool,
    screen_w: i32,
    screen_h: i32,
    atoms: Atoms,
    fonts: Arc<Fonts>,
    paths: AppPaths,
    cfg: Config,
    sensor_reader: SensorReader,
    load_reader: LoadReader,
    network_reader: NetworkReader,
    russian: bool,
    widgets: Vec<WidgetState>,
    drag_origins: Vec<(i32, i32)>,
    settings: Option<SettingsState>,
    dropdown: Option<DropdownState>,
    color_dialog: Option<ColorDialogState>,
    listener: UnixListener,
    pending_ipc: Vec<PendingIpc>,
    socket_path: PathBuf,
    _lock_file: File,
    start: Instant,
    next_tick: f64,
    pending_commit_at: Option<f64>,
    keysym_min: u8,
    keysym_per: usize,
    keysyms: Vec<u32>,
    dialog_title: String,
    widgets_hidden: bool,
    quitting: bool,
}

fn intern_atom(conn: &RustConnection, name: &str) -> Atom {
    conn.intern_atom(false, name.as_bytes())
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0)
}


fn set_atom_list(conn: &RustConnection, win: u32, prop: Atom, values: &[u32]) {
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        prop,
        AtomEnum::ATOM,
        values,
    );
}

fn set_cardinal(conn: &RustConnection, win: u32, prop: Atom, value: u32) {
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        prop,
        AtomEnum::CARDINAL,
        &[value],
    );
}

fn set_utf8(conn: &RustConnection, win: u32, prop: Atom, kind: Atom, text: &str) {
    let _ = conn.change_property8(PropMode::REPLACE, win, prop, kind, text.as_bytes());
}

impl App {
    fn window_root_pos(&self, win: u32) -> (i32, i32) {
        self.conn
            .translate_coordinates(win, self.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (r.dst_x as i32, r.dst_y as i32))
            .unwrap_or((0, 0))
    }

    fn workarea(&self) -> Option<Rect> {
        let reply = self
            .conn
            .get_property(false, self.root, self.atoms.net_workarea, AtomEnum::CARDINAL, 0, 4)
            .ok()?
            .reply()
            .ok()?;
        let values: Vec<u32> = reply.value32()?.collect();
        if values.len() >= 4 && values[2] > 0 && values[3] > 0 {
            Some((values[0] as i32, values[1] as i32, values[2] as i32, values[3] as i32))
        } else {
            None
        }
    }

    fn monitor_rects(&self) -> Vec<Rect> {
        if let Ok(cookie) = self.conn.randr_get_monitors(self.root, true) {
            if let Ok(reply) = cookie.reply() {
                let mut rects: Vec<Rect> = reply
                    .monitors
                    .iter()
                    .filter(|m| m.width > 0 && m.height > 0)
                    .map(|m| (m.x as i32, m.y as i32, m.width as i32, m.height as i32))
                    .collect();
                if !rects.is_empty() {
                    // Put the primary monitor first when available.
                    if let Some(pos) = reply.monitors.iter().position(|m| m.primary) {
                        rects.swap(0, pos);
                    }
                    if let Some((wx, wy, ww, wh)) = self.workarea() {
                        for rect in rects.iter_mut() {
                            let (rx, ry, rw, rh) = *rect;
                            let left = rx.max(wx);
                            let top = ry.max(wy);
                            let right = (rx + rw).min(wx + ww);
                            let bottom = (ry + rh).min(wy + wh);
                            if right > left && bottom > top {
                                *rect = (left, top, right - left, bottom - top);
                            }
                        }
                    }
                    return rects;
                }
            }
        }
        let mut rect = (0, 0, self.screen_w, self.screen_h);
        if let Some((wx, wy, ww, wh)) = self.workarea() {
            let left = rect.0.max(wx);
            let top = rect.1.max(wy);
            let right = (rect.0 + rect.2).min(wx + ww);
            let bottom = (rect.1 + rect.3).min(wy + wh);
            if right > left && bottom > top {
                rect = (left, top, right - left, bottom - top);
            }
        }
        vec![rect]
    }

    fn set_wm_props(&self, win: u32, kind: &str, title: &str, transient: Option<u32>) {
        set_utf8(
            &self.conn,
            win,
            self.atoms.net_wm_name,
            self.atoms.utf8_string,
            title,
        );
        set_utf8(
            &self.conn,
            win,
            self.atoms.wm_name,
            AtomEnum::STRING.into(),
            title,
        );
        let class = format!("{}\0{}\0", kind, kind);
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            self.atoms.wm_class,
            AtomEnum::STRING,
            class.as_bytes(),
        );
        set_cardinal(&self.conn, win, self.atoms.net_wm_pid, std::process::id());
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.wm_protocols,
            AtomEnum::ATOM,
            &[self.atoms.wm_delete],
        );
        if let Some(parent) = transient {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.wm_transient_for,
                AtomEnum::WINDOW,
                &[parent],
            );
        }
    }

    fn set_dock_hints(&self, win: u32) {
        set_atom_list(
            &self.conn,
            win,
            self.atoms.net_wm_window_type,
            &[self.atoms.net_wm_window_type_dock],
        );
        set_atom_list(
            &self.conn,
            win,
            self.atoms.net_wm_state,
            &[
                self.atoms.net_wm_state_above,
                self.atoms.net_wm_state_skip_taskbar,
                self.atoms.net_wm_state_skip_pager,
            ],
        );
        // Motif hints: decorations = 0.
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.motif_hints,
            self.atoms.motif_hints,
            &[2, 0, 0, 0, 0],
        );
    }

    fn set_above(&self, win: u32) {
        set_atom_list(
            &self.conn,
            win,
            self.atoms.net_wm_state,
            &[
                self.atoms.net_wm_state_above,
                self.atoms.net_wm_state_skip_taskbar,
                self.atoms.net_wm_state_skip_pager,
            ],
        );
    }

    fn set_settings_window_hints(&self, win: u32) {
        let w = SETTINGS_W;
        let h = SETTINGS_H;
        // PSize | PMinSize | PMaxSize: keep the settings window fixed-size.
        let hints = [
            1 << 1 | 1 << 4 | 1 << 5,
            0,
            0,
            w,
            h,
            w,
            h,
            w,
            h,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
        ];
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.wm_normal_hints,
            self.atoms.wm_size_hints,
            &hints,
        );
        set_atom_list(
            &self.conn,
            win,
            self.atoms.net_wm_allowed_actions,
            &[
                self.atoms.net_wm_action_move,
                self.atoms.net_wm_action_minimize,
                self.atoms.net_wm_action_close,
            ],
        );
    }

    fn create_window(
        &self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        override_redirect: bool,
        argb: bool,
        events: EventMask,
    ) -> (u32, u32, u8) {
        let wid = self.conn.generate_id().expect("X11 id");
        let gc = self.conn.generate_id().expect("X11 gc");
        let (depth, visual, colormap) = if argb {
            (
                32u8,
                self.argb_visual.unwrap_or(self.root_visual),
                self.argb_colormap.unwrap_or(self.root_colormap),
            )
        } else {
            (self.root_depth, self.root_visual, self.root_colormap)
        };
        let mut aux = CreateWindowAux::new()
            .border_pixel(Some(0))
            .colormap(Some(colormap))
            .event_mask(Some(events));
        if argb {
            aux = aux.background_pixmap(Some(x11rb::NONE));
        } else {
            aux = aux.background_pixel(Some(0));
        }
        if override_redirect {
            aux = aux.override_redirect(Some(1));
        }
        let _ = self.conn.create_window(
            depth,
            wid,
            self.root,
            x as i16,
            y as i16,
            width.max(1) as u16,
            height.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &aux,
        );
        let _ = self
            .conn
            .create_gc(gc, wid as u32, &CreateGCAux::new());
        (wid, gc, depth)
    }

    fn upload(
        &self,
        win: u32,
        gc: u32,
        depth: u8,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        let stride = width as usize * 4;
        if stride == 0 || height == 0 {
            return;
        }
        let max_rows = image_rows_per_request(self.conn.maximum_request_bytes(), width);
        if max_rows == 0 {
            return;
        }
        let mut y = 0u32;
        while y < height {
            let rows = ((height - y) as usize)
                .min(max_rows)
                .min(u16::MAX as usize) as u16;
            let start = y as usize * stride;
            let Some(end) = start.checked_add(rows as usize * stride) else {
                return;
            };
            let Some(chunk) = data.get(start..end) else {
                return;
            };
            let _ = self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                win,
                gc,
                width as u16,
                rows,
                0,
                y as i16,
                0,
                depth,
                chunk,
            );
            y += rows as u32;
        }
    }

    fn destroy_window(&self, win: u32, gc: u32) {
        let _ = self.conn.free_gc(gc);
        let _ = self.conn.destroy_window(win);
    }

    // ----------------------------------------------------------------------
    // Widget rendering / updates

    fn create_widget_state(&self, wc: &WidgetConfig) -> WidgetState {
        let px = wc.font_size as f32;
        let initial_text = if wc.kind == WidgetType::Custom {
            wc.text.clone()
        } else {
            "--".to_string()
        };
        let initial = self.fonts.measure(FontKind::MonoBold, &initial_text, px);
        let width = initial.width.ceil().max(1.0) as u32 + 6;
        let height = initial.height.ceil().max(1.0) as u32 + 4;
        let events = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::KEY_PRESS
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::FOCUS_CHANGE;
        let (win, gc, depth) =
            self.create_window(0, 0, width, height, false, self.use_argb, events);
        self.set_wm_props(
            win,
            "health-widget",
            tr(self.russian, APP_TITLE),
            None,
        );
        self.set_dock_hints(win);
        WidgetState {
            kind: wc.kind,
            win,
            gc,
            depth,
            argb: self.use_argb,
            x: 0,
            y: 0,
            width,
            height,
            last_value: None,
            last_network_rates: None,
            last_text: initial_text,
            alert: false,
            focused: false,
            dragging: false,
            drag_moved: false,
            drag_start: (0, 0),
            drag_offset: (0, 0),
            drag_target: (0, 0),
            drag_monitors: Vec::new(),
            buffer: Vec::new(),
        }
    }

    fn sync_widgets(&mut self) {
        let configs = self.cfg.widgets.clone();
        let mut old = std::mem::take(&mut self.widgets);
        let mut widgets = Vec::with_capacity(configs.len());
        let mut added_temp = false;
        let mut added_load = false;
        let mut removed_load = false;
        let mut added_network = false;
        let mut removed_network = false;
        for wc in &configs {
            if let Some(pos) = old.iter().position(|w| w.kind == wc.kind) {
                widgets.push(old.remove(pos));
            } else {
                widgets.push(self.create_widget_state(wc));
                match wc.kind {
                    WidgetType::Temperature => added_temp = true,
                    WidgetType::Load => added_load = true,
                    WidgetType::Network => added_network = true,
                    WidgetType::Ram | WidgetType::Custom => {}
                }
            }
        }
        for w in old {
            self.destroy_window(w.win, w.gc);
            if w.kind == WidgetType::Load {
                removed_load = true;
            }
            if w.kind == WidgetType::Network {
                removed_network = true;
            }
        }
        self.widgets = widgets;
        if added_temp {
            self.sensor_reader = SensorReader::default();
        }
        if added_load || removed_load {
            self.load_reader = LoadReader::new();
        }
        if added_network || removed_network {
            self.network_reader = NetworkReader::new();
        }
        if added_load {
            if let Some(wc) = configs.iter().find(|w| w.kind == WidgetType::Load) {
                self.load_reader.set_sensor(&wc.sensor);
                let _ = self.load_reader.read();
            }
        }
    }

    fn update_readings(&mut self, now: f64) {
        let count = self.widgets.len().min(self.cfg.widgets.len());
        for i in 0..count {
            let wc = self.cfg.widgets[i].clone();
            if wc.kind == WidgetType::Custom {
                continue;
            }
            let (value, text, alert, network_rates) = match wc.kind {
                WidgetType::Temperature => {
                    let (temp, _sensor) =
                        self.sensor_reader.read_temperature(&wc.sensor, now);
                    let alert = widget_alert(&wc, temp);
                    (temp, core::format_temperature(temp), alert, None)
                }
                WidgetType::Load => {
                    let load = self.load_reader.read_sensor(&wc.sensor);
                    let alert = widget_alert(&wc, load);
                    (load, core::format_load(load), alert, None)
                }
                WidgetType::Ram => {
                    let available = core::read_ram_available_mib(Path::new("/proc/meminfo"));
                    let alert = widget_alert(&wc, available);
                    (
                        available,
                        core::format_ram_available(
                            available,
                            wc.ram_unit,
                            wc.ram_show_unit,
                        ),
                        alert,
                        None,
                    )
                }
                WidgetType::Network => {
                    let rates = self.network_reader.read(&wc.network_interface, now);
                    let text = core::format_network_speed(
                        rates,
                        wc.network_unit,
                        wc.network_show_unit,
                        wc.network_arrows,
                        wc.network_arrow_style,
                    );
                    (rates.map(|(rx, _)| rx), text, false, Some(rates))
                }
                WidgetType::Custom => unreachable!(),
            };
            let changed = {
                let widget = &mut self.widgets[i];
                let changed = text != widget.last_text || alert != widget.alert;
                widget.last_value = value;
                widget.last_network_rates = network_rates.flatten();
                widget.last_text = text;
                widget.alert = alert;
                changed
            };
            if changed {
                self.redraw_widget(i);
            }
        }
    }

    fn refresh_temperature_readings(&mut self, now: f64) {
        let count = self.widgets.len().min(self.cfg.widgets.len());
        for i in 0..count {
            let wc = self.cfg.widgets[i].clone();
            if wc.kind != WidgetType::Temperature {
                continue;
            }
            let (temp, _sensor) = self.sensor_reader.read_temperature(&wc.sensor, now);
            let text = core::format_temperature(temp);
            let alert = widget_alert(&wc, temp);
            let changed = {
                let widget = &mut self.widgets[i];
                let changed = text != widget.last_text || alert != widget.alert;
                widget.last_value = temp;
                widget.last_text = text;
                widget.alert = alert;
                changed
            };
            if changed {
                self.redraw_widget(i);
            }
        }
    }

    fn redraw_widget(&mut self, idx: usize) {
        if self.widgets_hidden {
            return;
        }
        let Some(wc) = self.cfg.widgets.get(idx).cloned() else {
            return;
        };
        let Some(widget) = self.widgets.get(idx) else {
            return;
        };
        let px = wc.font_size as f32;
        let text = widget.last_text.clone();
        let size = self.fonts.measure(FontKind::MonoBold, &text, px);
        let width = size.width.ceil().max(1.0) as u32 + 6;
        let height = size.height.ceil().max(1.0) as u32 + 4;
        let size_changed = width != widget.width || height != widget.height;
        let (win, gc, depth, argb, alert, focused, dragging) = (
            widget.win,
            widget.gc,
            widget.depth,
            widget.argb,
            widget.alert,
            widget.focused,
            widget.dragging,
        );
        if size_changed {
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .width(Some(width))
                    .height(Some(height)),
            );
        }
        let mut canvas = Canvas::new(width, height);
        if !argb {
            canvas.fill(Color::rgb(0, 0, 0));
        }
        if focused {
            canvas.rounded_rect_ring(
                0,
                0,
                width as i32,
                height as i32,
                4.0,
                1.0,
                Color::rgb(255, 255, 255),
            );
        }
        let color = if alert {
            Color::from_hex(&wc.alert_color)
        } else {
            Color::from_hex(&wc.normal_color)
        };
        let shadow = Color::rgba(0, 0, 0, 242);
        for (dx, dy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
            self.fonts
                .draw_text(&mut canvas, FontKind::MonoBold, &text, 3 + dx, 2 + dy, px, shadow);
        }
        self.fonts
            .draw_text(&mut canvas, FontKind::MonoBold, &text, 3, 2, px, color);
        let buffer = canvas.to_x11_bytes(argb);
        self.upload(win, gc, depth, width, height, &buffer);
        {
            let widget = &mut self.widgets[idx];
            widget.width = width;
            widget.height = height;
            widget.buffer = buffer;
        }
        if size_changed && !dragging {
            self.reposition_widget(idx);
        }
        let _ = self.conn.flush();
    }

    fn reposition_widget(&mut self, idx: usize) {
        let Some(wc) = self.cfg.widgets.get(idx).cloned() else {
            return;
        };
        let Some(widget) = self.widgets.get(idx) else {
            return;
        };
        let width = widget.width as i32;
        let height = widget.height as i32;
        let occupied: Vec<Rect> = self
            .widgets
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != idx)
            .map(|(_, w)| (w.x, w.y, w.width as i32, w.height as i32))
            .collect();
        let monitors = self.monitor_rects();
        let (x, y) = match wc.custom_position() {
            Some((x, y)) => core::clamp_to_monitors(x, y, width, height, &monitors),
            None => {
                let primary = monitors.first().copied().unwrap_or((
                    0,
                    0,
                    self.screen_w,
                    self.screen_h,
                ));
                initial_position_avoiding(width, height, primary, &occupied)
            }
        };
        self.move_widget(idx, x, y);
    }

    fn move_widget(&mut self, idx: usize, x: i32, y: i32) {
        let Some(widget) = self.widgets.get_mut(idx) else {
            return;
        };
        if x == widget.x && y == widget.y {
            return;
        }
        let _ = self.conn.configure_window(
            widget.win,
            &ConfigureWindowAux::new().x(Some(x)).y(Some(y)),
        );
        widget.x = x;
        widget.y = y;
        let _ = self.conn.flush();
    }

    fn apply_config_to_widgets(&mut self, now: f64) {
        self.sync_widgets();
        if self.widgets_hidden {
            return;
        }
        self.refresh_temperature_readings(now);
        let count = self.widgets.len();
        for i in 0..count {
            let wc = self.cfg.widgets[i].clone();
            match wc.kind {
                WidgetType::Load => {
                    if self.load_reader.set_sensor(&wc.sensor) {
                        let _ = self.load_reader.read();
                        let widget = &mut self.widgets[i];
                        widget.last_value = None;
                        widget.last_text = "--".to_string();
                        widget.alert = false;
                    } else {
                        let alert = widget_alert(&wc, self.widgets[i].last_value);
                        self.widgets[i].alert = alert;
                    }
                }
                WidgetType::Ram => {
                    let available = core::read_ram_available_mib(Path::new("/proc/meminfo"));
                    self.widgets[i].last_value = available;
                    self.widgets[i].last_text = core::format_ram_available(
                        available,
                        wc.ram_unit,
                        wc.ram_show_unit,
                    );
                    self.widgets[i].alert = widget_alert(&wc, available);
                }
                WidgetType::Custom => {
                    self.widgets[i].last_value = None;
                    self.widgets[i].last_text = wc.text.clone();
                    self.widgets[i].alert = false;
                }
                WidgetType::Network => {
                    let interface_changed =
                        self.network_reader.set_interface(&wc.network_interface);
                    if interface_changed {
                        let _ = self.network_reader.read(&wc.network_interface, now);
                    }
                    let rates = if interface_changed {
                        None
                    } else {
                        self.widgets[i].last_network_rates
                    };
                    let text = core::format_network_speed(
                        rates,
                        wc.network_unit,
                        wc.network_show_unit,
                        wc.network_arrows,
                        wc.network_arrow_style,
                    );
                    self.widgets[i].last_value = rates.map(|(rx, _)| rx);
                    self.widgets[i].last_network_rates = rates;
                    self.widgets[i].last_text = text;
                    self.widgets[i].alert = false;
                }
                WidgetType::Temperature => {}
            }
            self.redraw_widget(i);
        }
        for i in 0..count {
            self.reposition_widget(i);
            if !self.widgets_hidden {
                let win = self.widgets[i].win;
                let _ = self.conn.map_window(win);
                self.set_above(win);
            }
        }
        if let Some(s) = self.settings.as_ref() {
            self.raise_window(s.win);
        }
        if let Some(d) = self.color_dialog.as_ref() {
            let _ = self.conn.configure_window(
                d.win,
                &ConfigureWindowAux::new()
                    .stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
            );
        }
        if let Some(d) = self.dropdown.as_ref() {
            let _ = self.conn.configure_window(
                d.win,
                &ConfigureWindowAux::new()
                    .stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
            );
        }
        let _ = self.conn.flush();
    }

    fn save_config_now(&mut self, cfg: &Config) -> Result<(), String> {
        let normalized = core::normalize_config(
            &serde_json::to_value(cfg).unwrap_or(serde_json::Value::Null),
        );
        self.paths
            .save_config(&normalized)
            .map(|_| ())
            .map_err(|e| e.to_string())?;
        self.cfg = normalized;
        Ok(())
    }

    fn sync_settings_positions(&mut self) {
        let positions: Vec<(Option<i32>, Option<i32>)> = self
            .cfg
            .widgets
            .iter()
            .map(|w| (w.x, w.y))
            .collect();
        if let Some(s) = self.settings.as_mut() {
            for (widget, (x, y)) in s.cfg.widgets.iter_mut().zip(positions.iter()) {
                widget.x = *x;
                widget.y = *y;
            }
        }
    }

    fn persist_positions_now(&mut self, indices: &[usize], now: f64) {
        let mut cfg = self.cfg.clone();
        for &i in indices {
            let Some(w) = self.widgets.get(i) else {
                continue;
            };
            let Some(wc) = cfg.widgets.get_mut(i) else {
                continue;
            };
            wc.x = Some(w.x);
            wc.y = Some(w.y);
        }
        if let Err(err) = self.paths.save_config(&cfg) {
            eprintln!("health-widget: cannot save config: {}", err);
        } else {
            self.cfg = cfg;
            self.sync_settings_positions();
        }
        let _ = now;
    }

    fn drag_widget(&mut self, idx: usize, root_x: i32, root_y: i32) {
        let Some(widget) = self.widgets.get(idx) else {
            return;
        };
        let start = widget.drag_start;
        let offset = widget.drag_offset;
        let width = widget.width as i32;
        let height = widget.height as i32;
        let monitors = if widget.drag_monitors.is_empty() {
            self.monitor_rects()
        } else {
            widget.drag_monitors.clone()
        };
        if self.cfg.grouped && self.drag_origins.len() == self.widgets.len() {
            let rects: Vec<(i32, i32, i32, i32)> = self
                .drag_origins
                .iter()
                .zip(self.widgets.iter())
                .map(|(o, w)| (o.0, o.1, w.width as i32, w.height as i32))
                .collect();
            let raw_dx = root_x - start.0;
            let raw_dy = root_y - start.1;
            let (dx, dy) = core::clamp_group_delta(&rects, &monitors, raw_dx, raw_dy);
            let origins = self.drag_origins.clone();
            for j in 0..self.widgets.len() {
                let (ox, oy) = origins[j];
                self.move_widget(j, ox + dx, oy + dy);
            }
            if let Some(w) = self.widgets.get_mut(idx) {
                w.drag_target = (w.x, w.y);
            }
        } else {
            let nx = root_x - offset.0;
            let ny = root_y - offset.1;
            let (nx, ny) = core::clamp_to_monitors(nx, ny, width, height, &monitors);
            if let Some(w) = self.widgets.get_mut(idx) {
                w.drag_target = (nx, ny);
            }
            self.move_widget(idx, nx, ny);
        }
    }

    fn cancel_drag(&mut self) {
        let mut any = false;
        for w in self.widgets.iter_mut() {
            if w.dragging {
                w.dragging = false;
                any = true;
            }
        }
        if any {
            let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        }
        self.drag_origins.clear();
    }

    fn finish_drag(&mut self, idx: usize, now: f64) {
        let moved = self
            .widgets
            .get(idx)
            .map(|w| w.drag_moved)
            .unwrap_or(false);
        if let Some(w) = self.widgets.get_mut(idx) {
            w.dragging = false;
        }
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        if moved {
            let indices: Vec<usize> = if self.cfg.grouped {
                (0..self.widgets.len()).collect()
            } else {
                vec![idx]
            };
            self.persist_positions_now(&indices, now);
        }
        self.drag_origins.clear();
    }

    // ----------------------------------------------------------------------
    // Settings window

    fn activate_window(&self, win: u32) {
        let event = ClientMessageEvent::new(
            32,
            win,
            self.atoms.net_active_window,
            [1u32, 0, 0, 0, 0],
        );
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        );
    }

    fn show_and_focus_settings(&self, win: u32) {
        self.activate_window(win);
        let _ = self.conn.map_window(win);
        self.raise_window(win);
        let _ = self.conn.set_input_focus(
            x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
            win,
            x11rb::CURRENT_TIME,
        );
        let _ = self.conn.flush();
    }

    fn open_settings(&mut self, now: f64) {
        if self.settings.is_some() {
            self.flush_pending_settings_commit(now);
        }
        let monitors = self.monitor_rects();
        let primary = monitors.first().copied().unwrap_or((
            0,
            0,
            self.screen_w,
            self.screen_h,
        ));
        let (mx, my, mw, mh) = primary;
        let center_x = mx + (mw - SETTINGS_W as i32) / 2;
        let center_y = my + (mh - SETTINGS_H as i32) / 2;
        let (center_x, center_y) = core::clamp_rect(
            center_x,
            center_y,
            SETTINGS_W as i32,
            SETTINGS_H as i32,
            primary,
        );
        if let Some(existing) = self.settings.as_mut() {
            let save_failed = existing.save_error.is_some();
            if !save_failed {
                existing.cfg = self.cfg.clone();
            }
            existing.sensors = core::list_sensors(Path::new("/sys"));
            existing.load_sensors = core::list_load_sensors(Path::new("/proc/stat"));
            existing.network_interfaces = core::list_network_interfaces();
            existing.selected = existing
                .selected
                .filter(|index| *index < existing.cfg.widgets.len())
                .or_else(|| {
                    if existing.cfg.widgets.is_empty() {
                        None
                    } else {
                        Some(0)
                    }
                });
            let (threshold_text, font_text, text_text) =
                settings_texts(&existing.cfg, existing.selected);
            existing.threshold_text = threshold_text;
            existing.font_text = font_text;
            existing.text_text = text_text;
            ensure_settings_selection_visible(existing);
            existing.threshold_invalid = false;
            existing.font_invalid = false;
            existing.text_invalid = false;
            if !save_failed {
                existing.save_error = None;
            }
            existing.autostart_error = None;
            existing.active = None;
            existing.select_all = false;
            existing.list_drag = None;
            existing.x = center_x;
            existing.y = center_y;
            let win = existing.win;
            self.set_settings_window_hints(win);
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(Some(center_x))
                    .y(Some(center_y)),
            );
            self.apply_config_to_widgets(now);
            self.render_settings();
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(Some(center_x))
                    .y(Some(center_y)),
            );
            self.show_and_focus_settings(win);
            return;
        }

        let sensors = core::list_sensors(Path::new("/sys"));
        let load_sensors = core::list_load_sensors(Path::new("/proc/stat"));
        let network_interfaces = core::list_network_interfaces();
        let cfg = self.cfg.clone();
        let selected = if cfg.widgets.is_empty() { None } else { Some(0) };
        let (threshold_text, font_text, text_text) = settings_texts(&cfg, selected);
        let x = center_x;
        let y = center_y;
        let events = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE
            | EventMask::KEY_PRESS
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::FOCUS_CHANGE;
        let (win, gc, depth) = self.create_window(
            x,
            y,
            SETTINGS_W,
            SETTINGS_H,
            false,
            false,
            events,
        );
        self.set_wm_props(
            win,
            "health-widget",
            tr(self.russian, SETTINGS_TITLE),
            None,
        );
        self.set_settings_window_hints(win);
        self.set_above(win);
        let state = SettingsState {
            win,
            gc,
            depth,
            x,
            y,
            width: SETTINGS_W,
            height: SETTINGS_H,
            buffer: Vec::new(),
            pixels: Vec::new(),
            cfg,
            sensors,
            load_sensors,
            network_interfaces,
            selected,
            list_scroll: 0,
            threshold_text,
            font_text,
            text_text,
            threshold_invalid: false,
            font_invalid: false,
            text_invalid: false,
            save_error: None,
            autostart_error: None,
            active: None,
            select_all: false,
            list_drag: None,
            hover: None,
            hits: Vec::new(),
        };
        self.settings = Some(state);
        self.render_settings();
        let _ = self.conn.map_window(win);
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new()
                .x(Some(center_x))
                .y(Some(center_y)),
        );
        self.show_and_focus_settings(win);
    }

    fn raise_window(&self, win: u32) {
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
        );
    }

    fn settings_status_messages(&self, s: &SettingsState) -> Vec<String> {
        let mut messages = Vec::new();
        if let Some(error) = &s.save_error {
            messages.push(
                tr(self.russian, SAVE_ERROR).replace("{error}", error),
            );
        }
        if let Some(error) = &s.autostart_error {
            messages.push(
                tr(self.russian, AUTOSTART_ERROR).replace("{error}", error),
            );
        }
        if s.threshold_invalid {
            let kind = s
                .selected
                .and_then(|i| s.cfg.widgets.get(i))
                .map(|w| w.kind);
            let template = match kind {
                Some(WidgetType::Load) => INVALID_LOAD_THRESHOLD,
                Some(WidgetType::Ram) => INVALID_RAM_THRESHOLD,
                _ => INVALID_THRESHOLD,
            };
            messages.push(tr(self.russian, template).to_string());
        }
        if s.font_invalid {
            messages.push(tr(self.russian, INVALID_FONT).to_string());
        }
        if s.text_invalid {
            messages.push(tr(self.russian, INVALID_CUSTOM_TEXT).to_string());
        }
        messages
    }

    fn render_settings(&mut self) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        let mut canvas = Canvas::new(s.width, s.height);
        let hits = self.draw_settings(s, &mut canvas);
        let bytes = canvas.to_x11_bytes(false);
        let (win, gc, depth, width, height) = (s.win, s.gc, s.depth, s.width, s.height);
        self.upload(win, gc, depth, width, height, &bytes);
        let _ = self.conn.flush();
        if let Some(state) = self.settings.as_mut() {
            state.buffer = bytes;
            state.pixels = canvas.pixels;
            state.hits = hits;
        }
    }

    fn update_settings_regions(&mut self, regions: &[Rect]) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        if s.pixels.len() != (s.width as usize) * (s.height as usize) * 4 || regions.is_empty() {
            self.render_settings();
            return;
        }
        let mut canvas = Canvas::from_pixels(s.width, s.height, s.pixels.clone());
        let mut hits = Vec::new();
        for region in regions {
            if region.2 <= 0 || region.3 <= 0 {
                continue;
            }
            canvas.set_clip(Some(*region));
            hits = self.draw_settings(s, &mut canvas);
        }
        canvas.set_clip(None);
        let (win, gc, depth) = (s.win, s.gc, s.depth);
        for region in regions {
            self.upload_region(win, gc, depth, &canvas, *region);
        }
        let _ = self.conn.flush();
        if let Some(state) = self.settings.as_mut() {
            state.pixels = canvas.pixels;
            if !hits.is_empty() {
                state.hits = hits;
            }
        }
    }

    fn upload_region(&self, win: u32, gc: u32, depth: u8, canvas: &Canvas, rect: Rect) {
        let (x, y, w, h) = rect;
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(canvas.width as i32);
        let y1 = (y + h).min(canvas.height as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let rw = (x1 - x0) as u32;
        let rh = (y1 - y0) as u32;
        let stride = canvas.width as usize;
        let mut data = Vec::with_capacity((rw as usize) * (rh as usize) * 4);
        for row in y0..y1 {
            let start = (row as usize * stride + x0 as usize) * 4;
            let end = start + (rw as usize) * 4;
            for px in canvas.pixels[start..end].chunks_exact(4) {
                data.extend_from_slice(&[px[2], px[1], px[0], 0]);
            }
        }
        let max_rows = image_rows_per_request(self.conn.maximum_request_bytes(), rw)
            .max(1)
            .min(u16::MAX as usize);
        let mut row = 0u32;
        while row < rh {
            let rows = ((rh - row) as usize).min(max_rows) as u16;
            let start = row as usize * rw as usize * 4;
            let end = start + rows as usize * rw as usize * 4;
            let _ = self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                win,
                gc,
                rw as u16,
                rows,
                x0 as i16,
                (y0 as u16 + row as u16) as i16,
                0,
                depth,
                &data[start..end],
            );
            row += rows as u32;
        }
    }

    fn draw_settings(&self, s: &SettingsState, canvas: &mut Canvas) -> Vec<Hit> {
        let russian = self.russian;
        let fonts = &self.fonts;
        let auto_key = core::auto_sensor_key(&s.sensors);
        let auto_label = match auto_key {
            Some(key) => format!("{} ({})", tr(russian, AUTO_OPTION), key),
            None => tr(russian, AUTO_OPTION).to_string(),
        };

        canvas.fill(Color::rgb(0xF5, 0xF6, 0xF8));

        let card = Color::rgb(255, 255, 255);
        let card_border = Color::rgb(0xE4, 0xE8, 0xEF);
        let warm = Color::rgb(0xFF, 0xF8, 0xF5);
        let warm_border = Color::rgb(0xF7, 0xDF, 0xD5);
        let warm_control_border = Color::rgb(0xF0, 0xD5, 0xCA);
        let title_color = Color::rgb(0x0F, 0x17, 0x2A);
        let label_color = Color::rgb(0x5B, 0x6B, 0x80);
        let muted = Color::rgb(0x64, 0x74, 0x8B);
        let footer_text = Color::rgb(0x33, 0x41, 0x55);
        let control_bg = Color::rgb(0xF8, 0xFA, 0xFC);
        let border = Color::rgb(0xDC, 0xE3, 0xED);
        let button_border = Color::rgb(0xD8, 0xE0, 0xEB);
        let accent = Color::rgb(0x25, 0x63, 0xEB);
        let accent_text = Color::rgb(0x1D, 0x4E, 0xD8);
        let accent_soft = Color::rgb(0xEE, 0xF4, 0xFF);
        let accent_soft_border = Color::rgb(0xD3, 0xE1, 0xFC);
        let selected_border = Color::rgb(0xC9, 0xDB, 0xFF);
        let focus_ring = Color::rgb(0xDB, 0xEA, 0xFE);
        let invalid_border = Color::rgb(0xDC, 0x26, 0x26);
        let invalid_bg = Color::rgb(0xFE, 0xF2, 0xF2);
        let unit_bg = Color::rgb(0xEE, 0xF2, 0xF7);
        let unit_color = Color::rgb(0x33, 0x41, 0x55);
        let alert_chip_bg = Color::rgb(0xFD, 0xEC, 0xE4);
        let alert_chip_text = Color::rgb(0xC2, 0x41, 0x0C);
        let divider = Color::rgb(0xE8, 0xEC, 0xF2);

        let mut hits = Vec::new();

        // Header.
        draw_text_mid(
            canvas,
            fonts,
            FontKind::Bold,
            tr(russian, SETTINGS_HEADER),
            24,
            34,
            22.0,
            title_color,
        );
        let header_context = s
            .selected
            .and_then(|index| s.cfg.widgets.get(index))
            .map(|wc| widget_list_label(wc, russian))
            .unwrap_or_else(|| tr(russian, APP_TITLE).to_string());
        draw_text_right_mid(
            canvas,
            fonts,
            FontKind::Regular,
            &header_context,
            SETTINGS_W as i32 - 24,
            35,
            13.0,
            label_color,
        );

        // Sidebar with the widget list.
        canvas.rounded_rect(SIDEBAR_X, SIDEBAR_Y, SIDEBAR_W, SIDEBAR_H, 16.0, card);
        canvas.rounded_rect_ring(
            SIDEBAR_X,
            SIDEBAR_Y,
            SIDEBAR_W,
            SIDEBAR_H,
            16.0,
            1.0,
            card_border,
        );
        draw_text_mid(
            canvas,
            fonts,
            FontKind::Bold,
            tr(russian, WIDGETS_LABEL),
            44,
            96,
            15.0,
            title_color,
        );

        let list_scroll = s
            .list_scroll
            .min(s.cfg.widgets.len().saturating_sub(LIST_VISIBLE_ROWS));
        for (index, wc) in s
            .cfg
            .widgets
            .iter()
            .enumerate()
            .skip(list_scroll)
            .take(LIST_VISIBLE_ROWS)
        {
            let row_slot = index - list_scroll;
            let y = LIST_Y + row_slot as i32 * LIST_ROW_H;
            let row_rect = (LIST_X, y, LIST_W, LIST_ROW_BODY_H);
            let selected = s.selected == Some(index);
            let hovered = s.hover == Some(HitKind::SelectWidget(index));
            if selected {
                canvas.rounded_rect(
                    row_rect.0,
                    row_rect.1,
                    row_rect.2,
                    row_rect.3,
                    10.0,
                    accent_soft,
                );
                canvas.rounded_rect_ring(
                    row_rect.0,
                    row_rect.1,
                    row_rect.2,
                    row_rect.3,
                    10.0,
                    1.0,
                    selected_border,
                );
            } else if hovered {
                canvas.rounded_rect(
                    row_rect.0,
                    row_rect.1,
                    row_rect.2,
                    row_rect.3,
                    10.0,
                    control_bg,
                );
            }
            draw_widget_icon(canvas, wc.kind, LIST_X + 10, y + (LIST_ROW_BODY_H - 24) / 2);
            let list_label = widget_list_label(wc, russian);
            let text_kind = if selected {
                FontKind::Bold
            } else {
                FontKind::Regular
            };
            let text_color = if selected { accent_text } else { title_color };
            let text_h = fonts.measure(text_kind, &list_label, 13.0).height.ceil() as i32;
            fonts.draw_text_clipped(
                canvas,
                text_kind,
                &list_label,
                LIST_X + 44,
                y + (LIST_ROW_BODY_H - text_h) / 2,
                LIST_W - 96,
                13.0,
                text_color,
            );

            let del_rect = (
                LIST_X + LIST_W - 36,
                y + (LIST_ROW_BODY_H - 28) / 2,
                28,
                28,
            );
            let del_hover = s.hover == Some(HitKind::DeleteWidget(index));
            if del_hover {
                canvas.rounded_rect(
                    del_rect.0,
                    del_rect.1,
                    del_rect.2,
                    del_rect.3,
                    8.0,
                    Color::rgb(0xFE, 0xE4, 0xE2),
                );
            }
            let tw = fonts.measure(FontKind::Bold, "×", 16.0).width.ceil() as i32;
            fonts.draw_text_centered_v(
                canvas,
                FontKind::Bold,
                "×",
                del_rect.0 + (del_rect.2 - tw) / 2,
                del_rect.1,
                del_rect.3,
                16.0,
                if del_hover { invalid_border } else { muted },
            );
            hits.push(Hit {
                rect: del_rect,
                kind: HitKind::DeleteWidget(index),
            });
            hits.push(Hit {
                rect: row_rect,
                kind: HitKind::SelectWidget(index),
            });
        }

        if let Some(drag) = s.list_drag {
            if drag.target != drag.index {
                let visible_slot = drag.target.saturating_sub(list_scroll);
                if visible_slot < LIST_VISIBLE_ROWS {
                    let line_y = if drag.target < drag.index {
                        LIST_Y + visible_slot as i32 * LIST_ROW_H - 3
                    } else {
                        LIST_Y + (visible_slot as i32 + 1) * LIST_ROW_H - 3
                    };
                    canvas.rounded_rect(LIST_X, line_y, LIST_W, 3, 1.5, accent);
                }
            }
        }

        let add_hover = s.hover == Some(HitKind::AddWidget);
        canvas.rounded_rect(
            ADD_BUTTON_RECT.0,
            ADD_BUTTON_RECT.1,
            ADD_BUTTON_RECT.2,
            ADD_BUTTON_RECT.3,
            10.0,
            if add_hover {
                Color::rgb(0xDB, 0xEA, 0xFE)
            } else {
                accent_soft
            },
        );
        canvas.rounded_rect_ring(
            ADD_BUTTON_RECT.0,
            ADD_BUTTON_RECT.1,
            ADD_BUTTON_RECT.2,
            ADD_BUTTON_RECT.3,
            10.0,
            1.0,
            accent_soft_border,
        );
        let add_label = format!("+  {}", tr(russian, ADD_BUTTON));
        let add_w = fonts
            .measure(FontKind::Bold, &add_label, 12.5)
            .width
            .ceil() as i32;
        fonts.draw_text_centered_v(
            canvas,
            FontKind::Bold,
            &add_label,
            ADD_BUTTON_RECT.0 + (ADD_BUTTON_RECT.2 - add_w) / 2,
            ADD_BUTTON_RECT.1,
            ADD_BUTTON_RECT.3,
            12.5,
            accent,
        );
        hits.push(Hit {
            rect: ADD_BUTTON_RECT,
            kind: HitKind::AddWidget,
        });

        let selected_widget = s
            .selected
            .and_then(|index| s.cfg.widgets.get(index).map(|wc| (index, wc)));
        if let Some((_, wc)) = selected_widget {
            let is_load = wc.kind == WidgetType::Load;
            let is_ram = wc.kind == WidgetType::Ram;
            let is_custom = wc.kind == WidgetType::Custom;
            let is_network = wc.kind == WidgetType::Network;
            let card1_y = 68;
            let card1_h = if is_ram {
                RAM_VIEW_CARD_H
            } else if is_network {
                NETWORK_VIEW_CARD_H
            } else {
                276
            };
            canvas.rounded_rect(PANEL_X, card1_y, PANEL_W, card1_h, 16.0, card);
            canvas.rounded_rect_ring(
                PANEL_X,
                card1_y,
                PANEL_W,
                card1_h,
                16.0,
                1.0,
                card_border,
            );
            draw_text_mid(
                canvas,
                fonts,
                FontKind::Bold,
                tr(russian, VIEW_CARD),
                FIELD_X,
                100,
                16.0,
                title_color,
            );

            let (sensor_y, text_y) = if is_custom {
                (None, Some(WIDGET_FIELD_Y))
            } else if is_ram || is_network {
                (None, None)
            } else {
                (Some(WIDGET_FIELD_Y), None)
            };

            if let Some(sy) = sensor_y {
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, SENSOR_LABEL),
                    FIELD_X,
                    sy - 12,
                    13.0,
                    label_color,
                );
                let selected_sensor_label = if is_load {
                    load_sensor_label(&wc.sensor, russian)
                } else if wc.sensor == "auto" {
                    auto_label.clone()
                } else if let Some(sensor) = s.sensors.iter().find(|x| x.key == wc.sensor) {
                    sensor_label(sensor, russian)
                } else {
                    wc.sensor.clone()
                };
                let sensor_rect = (FIELD_X, sy, FIELD_W, FIELD_H);
                let sensor_hover = s.hover == Some(HitKind::Sensor);
                draw_control_box(
                    canvas,
                    sensor_rect,
                    control_bg,
                    if sensor_hover { accent } else { border },
                    false,
                    false,
                );
                draw_text_clipped_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    &selected_sensor_label,
                    FIELD_X + 14,
                    sy + FIELD_H / 2,
                    FIELD_W - 44,
                    13.0,
                    title_color,
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    "▾",
                    FIELD_X + FIELD_W - 24,
                    sy,
                    FIELD_H,
                    13.0,
                    muted,
                );
                hits.push(Hit {
                    rect: sensor_rect,
                    kind: HitKind::Sensor,
                });
            }

            if is_network {
                let interface_label_y = NETWORK_INTERFACE_Y;
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, NETWORK_INTERFACE_LABEL),
                    FIELD_X,
                    interface_label_y - 12,
                    13.0,
                    label_color,
                );
                let interface_rect =
                    (FIELD_X, NETWORK_INTERFACE_Y, FIELD_W, FIELD_H);
                let interface_hover = s.hover == Some(HitKind::NetworkInterface);
                draw_control_box(
                    canvas,
                    interface_rect,
                    control_bg,
                    if interface_hover { accent } else { border },
                    false,
                    false,
                );
                let interface_text =
                    network_interface_display(wc, &s.network_interfaces, russian);
                draw_text_clipped_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    &interface_text,
                    FIELD_X + 14,
                    NETWORK_INTERFACE_Y + FIELD_H / 2,
                    FIELD_W - 44,
                    13.0,
                    title_color,
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    "▾",
                    FIELD_X + FIELD_W - 24,
                    NETWORK_INTERFACE_Y,
                    FIELD_H,
                    13.0,
                    muted,
                );
                hits.push(Hit {
                    rect: interface_rect,
                    kind: HitKind::NetworkInterface,
                });

            }

            if is_ram {
                let unit_y = RAM_UNIT_Y;
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, RAM_UNIT_LABEL),
                    FIELD_X,
                    unit_y - 12,
                    13.0,
                    label_color,
                );
                let unit_rect = (FIELD_X, unit_y, FIELD_W, FIELD_H);
                let unit_hover = s.hover == Some(HitKind::Unit);
                draw_control_box(
                    canvas,
                    unit_rect,
                    control_bg,
                    if unit_hover { accent } else { border },
                    false,
                    false,
                );
                let unit_label = ram_unit_label(wc.ram_unit, russian);
                draw_text_clipped_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    &unit_label,
                    FIELD_X + 14,
                    unit_y + FIELD_H / 2,
                    FIELD_W - 44,
                    13.0,
                    title_color,
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    "▾",
                    FIELD_X + FIELD_W - 24,
                    unit_y,
                    FIELD_H,
                    13.0,
                    muted,
                );
                hits.push(Hit {
                    rect: unit_rect,
                    kind: HitKind::Unit,
                });
            }

            if let Some(ty) = text_y {
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, CUSTOM_TEXT_LABEL),
                    FIELD_X,
                    ty - 12,
                    13.0,
                    label_color,
                );
                let text_rect = (FIELD_X, ty, FIELD_W, FIELD_H);
                let text_active = s.active == Some(Field::Text);
                if text_active && !s.text_invalid {
                    canvas.rounded_rect_ring(
                        text_rect.0 - 3,
                        text_rect.1 - 3,
                        text_rect.2 + 6,
                        text_rect.3 + 6,
                        14.0,
                        3.0,
                        focus_ring,
                    );
                }
                draw_control_box(
                    canvas,
                    text_rect,
                    if s.text_invalid {
                        invalid_bg
                    } else if text_active {
                        card
                    } else {
                        control_bg
                    },
                    if s.text_invalid {
                        invalid_border
                    } else if text_active {
                        accent
                    } else {
                        border
                    },
                    false,
                    false,
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    &s.text_text,
                    FIELD_X + 14,
                    ty,
                    FIELD_H,
                    13.0,
                    title_color,
                );
                if text_active && !s.select_all {
                    let tw = fonts.measure(FontKind::Regular, &s.text_text, 13.0).width;
                    canvas.rounded_rect(
                        FIELD_X + 14 + tw as i32 + 1,
                        ty + 12,
                        1,
                        18,
                        0.0,
                        accent,
                    );
                }
                hits.push(Hit {
                    rect: text_rect,
                    kind: HitKind::Text,
                });
            }

            draw_text_mid(
                canvas,
                fonts,
                FontKind::Regular,
                tr(russian, FONT_LABEL),
                FIELD_X,
                WIDGET_FONT_Y - 14,
                13.0,
                label_color,
            );
            let font_rect = (FIELD_X, WIDGET_FONT_Y, FIELD_W, FIELD_H);
            let font_active = s.active == Some(Field::Font);
            if font_active && !s.font_invalid {
                canvas.rounded_rect_ring(
                    font_rect.0 - 3,
                    font_rect.1 - 3,
                    font_rect.2 + 6,
                    font_rect.3 + 6,
                    14.0,
                    3.0,
                    focus_ring,
                );
            }
            draw_control_box(
                canvas,
                font_rect,
                if s.font_invalid {
                    invalid_bg
                } else if font_active {
                    card
                } else {
                    control_bg
                },
                if s.font_invalid {
                    invalid_border
                } else if font_active {
                    accent
                } else {
                    border
                },
                false,
                false,
            );
            fonts.draw_text_centered_v(
                canvas,
                FontKind::Regular,
                &s.font_text,
                FIELD_X + 14,
                WIDGET_FONT_Y,
                FIELD_H,
                13.0,
                title_color,
            );
            if font_active && !s.select_all {
                let tw = fonts.measure(FontKind::Regular, &s.font_text, 13.0).width;
                canvas.rounded_rect(
                    FIELD_X + 14 + tw as i32 + 1,
                    WIDGET_FONT_Y + 12,
                    1,
                    18,
                    0.0,
                    accent,
                );
            }
            draw_unit(
                canvas,
                FIELD_X + FIELD_W - 12,
                WIDGET_FONT_Y,
                "px",
                unit_bg,
                unit_color,
                fonts,
            );
            hits.push(Hit {
                rect: font_rect,
                kind: HitKind::Font,
            });

            draw_text_mid(
                canvas,
                fonts,
                FontKind::Regular,
                tr(russian, NORMAL_COLOR_LABEL),
                FIELD_X,
                WIDGET_NORMAL_Y - 14,
                13.0,
                label_color,
            );
            let normal_rect = (FIELD_X, WIDGET_NORMAL_Y, FIELD_W, FIELD_H);
            draw_color_button(
                canvas,
                normal_rect,
                &wc.normal_color,
                s.hover == Some(HitKind::NormalColor),
                control_bg,
                border,
                accent,
                fonts,
            );
            hits.push(Hit {
                rect: normal_rect,
                kind: HitKind::NormalColor,
            });

            if is_ram {
                let show_y = RAM_SHOW_Y;
                let show_hover = s.hover == Some(HitKind::ShowUnits);
                draw_checkbox(
                    canvas,
                    FIELD_X,
                    show_y - 9,
                    wc.ram_show_unit,
                    show_hover,
                );
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, RAM_SHOW_UNIT_LABEL),
                    FIELD_X + 28,
                    show_y,
                    13.0,
                    footer_text,
                );
                hits.push(Hit {
                    rect: (FIELD_X, show_y - 14, FIELD_W, 28),
                    kind: HitKind::ShowUnits,
                });
            }

            if is_network {
                let unit_y = NETWORK_UNIT_Y;
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, NETWORK_UNIT_LABEL),
                    FIELD_X,
                    unit_y - 12,
                    13.0,
                    label_color,
                );
                let unit_rect = (FIELD_X, unit_y, FIELD_W, FIELD_H);
                let unit_hover = s.hover == Some(HitKind::NetworkUnit);
                draw_control_box(
                    canvas,
                    unit_rect,
                    control_bg,
                    if unit_hover { accent } else { border },
                    false,
                    false,
                );
                let unit_label = network_unit_label(wc.network_unit, russian);
                draw_text_clipped_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    &unit_label,
                    FIELD_X + 14,
                    unit_y + FIELD_H / 2,
                    FIELD_W - 44,
                    13.0,
                    title_color,
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    "▾",
                    FIELD_X + FIELD_W - 24,
                    unit_y,
                    FIELD_H,
                    13.0,
                    muted,
                );
                hits.push(Hit {
                    rect: unit_rect,
                    kind: HitKind::NetworkUnit,
                });

                let arrows_hover = s.hover == Some(HitKind::ArrowsEnabled);
                let show_unit_hover = s.hover == Some(HitKind::ShowUnits);
                draw_checkbox(
                    canvas,
                    FIELD_X,
                    NETWORK_SHOW_UNIT_Y - 9,
                    wc.network_show_unit,
                    show_unit_hover,
                );
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, NETWORK_SHOW_UNIT_LABEL),
                    FIELD_X + 28,
                    NETWORK_SHOW_UNIT_Y,
                    13.0,
                    footer_text,
                );
                hits.push(Hit {
                    rect: (FIELD_X, NETWORK_SHOW_UNIT_Y - 14, FIELD_W, 28),
                    kind: HitKind::ShowUnits,
                });
                draw_checkbox(
                    canvas,
                    FIELD_X,
                    NETWORK_ARROWS_Y - 9,
                    wc.network_arrows,
                    arrows_hover,
                );
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, NETWORK_ARROWS_LABEL),
                    FIELD_X + 28,
                    NETWORK_ARROWS_Y,
                    13.0,
                    footer_text,
                );
                hits.push(Hit {
                    rect: (FIELD_X, NETWORK_ARROWS_Y - 14, FIELD_W, 28),
                    kind: HitKind::ArrowsEnabled,
                });

                let arrow_enabled = wc.network_arrows;
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    tr(russian, NETWORK_ARROW_STYLE_LABEL),
                    FIELD_X,
                    NETWORK_ARROW_STYLE_Y - 12,
                    13.0,
                    if arrow_enabled { label_color } else { muted },
                );
                let arrow_rect =
                    (FIELD_X, NETWORK_ARROW_STYLE_Y, FIELD_W, FIELD_H);
                let arrow_hover =
                    arrow_enabled && s.hover == Some(HitKind::ArrowStyle);
                draw_control_box(
                    canvas,
                    arrow_rect,
                    if arrow_enabled { control_bg } else { unit_bg },
                    if arrow_hover { accent } else { border },
                    false,
                    false,
                );
                let arrow_label = wc.network_arrow_style.pair();
                draw_text_clipped_mid(
                    canvas,
                    fonts,
                    FontKind::Regular,
                    &arrow_label,
                    FIELD_X + 14,
                    NETWORK_ARROW_STYLE_Y + FIELD_H / 2,
                    FIELD_W - 44,
                    13.0,
                    if arrow_enabled { title_color } else { muted },
                );
                fonts.draw_text_centered_v(
                    canvas,
                    FontKind::Regular,
                    "▾",
                    FIELD_X + FIELD_W - 24,
                    NETWORK_ARROW_STYLE_Y,
                    FIELD_H,
                    13.0,
                    muted,
                );
                if arrow_enabled {
                    hits.push(Hit {
                        rect: arrow_rect,
                        kind: HitKind::ArrowStyle,
                    });
                }
            }

            if !is_custom && !is_network {
                let card2_y = if is_ram { RAM_ALERT_CARD_Y } else { ALERT_CARD_Y };
                let card2_h = if wc.alert_enabled { 204 } else { 104 };
                canvas.rounded_rect(PANEL_X, card2_y, PANEL_W, card2_h, 16.0, warm);
                canvas.rounded_rect_ring(
                    PANEL_X,
                    card2_y,
                    PANEL_W,
                    card2_h,
                    16.0,
                    1.0,
                    warm_border,
                );
                let alert_hover = s.hover == Some(HitKind::AlertEnabled);
                draw_checkbox(
                    canvas,
                    FIELD_X,
                    card2_y + 32 - 9,
                    wc.alert_enabled,
                    alert_hover,
                );
                draw_text_mid(
                    canvas,
                    fonts,
                    FontKind::Bold,
                    tr(russian, ALERT_CARD),
                    FIELD_X + 28,
                    card2_y + 32,
                    16.0,
                    title_color,
                );
                hits.push(Hit {
                    rect: (FIELD_X, card2_y + 18, FIELD_W, 28),
                    kind: HitKind::AlertEnabled,
                });

                if !wc.alert_enabled {
                    draw_text_right_mid(
                        canvas,
                        fonts,
                        FontKind::Regular,
                        tr(russian, ALERT_OFF_STATUS),
                        PANEL_X + PANEL_W - 24,
                        card2_y + 32,
                        13.0,
                        muted,
                    );
                    draw_text_mid(
                        canvas,
                        fonts,
                        FontKind::Regular,
                        tr(russian, ALERT_OFF_HINT),
                        FIELD_X,
                        card2_y + 62,
                        13.0,
                        label_color,
                    );
                } else {
                    let threshold_y = card2_y + ALERT_THRESHOLD_OFFSET;
                    let threshold_label = if is_ram {
                        RAM_THRESHOLD_LABEL
                    } else if is_load {
                        LOAD_THRESHOLD_LABEL
                    } else {
                        THRESHOLD_LABEL
                    };
                    draw_text_mid(
                        canvas,
                        fonts,
                        FontKind::Regular,
                        tr(russian, threshold_label),
                        FIELD_X,
                        threshold_y - 14,
                        13.0,
                        label_color,
                    );
                    let threshold_rect = (FIELD_X, threshold_y, FIELD_W, FIELD_H);
                    let threshold_active = s.active == Some(Field::Threshold);
                    if threshold_active && !s.threshold_invalid {
                        canvas.rounded_rect_ring(
                            threshold_rect.0 - 3,
                            threshold_rect.1 - 3,
                            threshold_rect.2 + 6,
                            threshold_rect.3 + 6,
                            14.0,
                            3.0,
                            focus_ring,
                        );
                    }
                    draw_control_box(
                        canvas,
                        threshold_rect,
                        if s.threshold_invalid {
                            invalid_bg
                        } else {
                            card
                        },
                        if s.threshold_invalid {
                            invalid_border
                        } else if threshold_active {
                            accent
                        } else {
                            warm_control_border
                        },
                        false,
                        false,
                    );
                    fonts.draw_text_centered_v(
                        canvas,
                        FontKind::Regular,
                        &s.threshold_text,
                        FIELD_X + 14,
                        threshold_y,
                        FIELD_H,
                        13.0,
                        title_color,
                    );
                    if threshold_active && !s.select_all {
                        let tw = fonts
                            .measure(FontKind::Regular, &s.threshold_text, 13.0)
                            .width;
                        canvas.rounded_rect(
                            FIELD_X + 14 + tw as i32 + 1,
                            threshold_y + 12,
                            1,
                            18,
                            0.0,
                            accent,
                        );
                    }
                    let threshold_unit = if is_ram {
                        "Mb"
                    } else if is_load {
                        "%"
                    } else {
                        "°C"
                    };
                    draw_unit(
                        canvas,
                        FIELD_X + FIELD_W - 12,
                        threshold_y,
                        threshold_unit,
                        alert_chip_bg,
                        alert_chip_text,
                        fonts,
                    );
                    hits.push(Hit {
                        rect: threshold_rect,
                        kind: HitKind::Threshold,
                    });

                    let alert_label_y = card2_y + ALERT_COLOR_LABEL_OFFSET;
                    draw_text_mid(
                        canvas,
                        fonts,
                        FontKind::Regular,
                        tr(
                            russian,
                            if is_ram {
                                RAM_ALERT_COLOR_LABEL
                            } else {
                                ALERT_COLOR_LABEL
                            },
                        ),
                        FIELD_X,
                        alert_label_y,
                        13.0,
                        label_color,
                    );
                    let alert_rect = (
                        FIELD_X,
                        card2_y + ALERT_COLOR_FIELD_OFFSET,
                        FIELD_W,
                        FIELD_H,
                    );
                    draw_color_button(
                        canvas,
                        alert_rect,
                        &wc.alert_color,
                        s.hover == Some(HitKind::AlertColor),
                        card,
                        warm_control_border,
                        accent,
                        fonts,
                    );
                    hits.push(Hit {
                        rect: alert_rect,
                        kind: HitKind::AlertColor,
                    });
                }
            }
        } else {
            draw_text_clipped_mid(
                canvas,
                fonts,
                FontKind::Regular,
                tr(russian, EMPTY_SETTINGS_HINT),
                FIELD_X,
                100,
                FIELD_W,
                14.0,
                label_color,
            );
        }

        // Footer: checkboxes on the left, language and Hide on the right.
        canvas.rounded_rect(
            24,
            FOOTER_DIVIDER_Y,
            SETTINGS_W as i32 - 48,
            1,
            0.0,
            divider,
        );
        let autostart_checked =
            core::autostart_enabled(&self.paths.autostart_path, &self.paths.executable_path);
        let checkbox_items = [
            (
                16,
                12,
                140,
                tr(russian, GROUP_MENU),
                self.cfg.grouped,
                HitKind::Grouped,
            ),
            (
                145,
                141,
                215,
                tr(russian, LOCK_MOVE_MENU),
                self.cfg.move_locked,
                HitKind::MoveLocked,
            ),
            (
                365,
                361,
                126,
                tr(russian, AUTOSTART_LABEL),
                autostart_checked,
                HitKind::Autostart,
            ),
        ];
        for (box_x, hit_x, hit_w, label, checked, kind) in checkbox_items.iter() {
            let hovered = s.hover == Some(*kind);
            draw_checkbox(canvas, *box_x, FOOTER_CY - 9, *checked, hovered);
            draw_text_mid(
                canvas,
                fonts,
                FontKind::Regular,
                label,
                *box_x + 28,
                FOOTER_CY,
                13.0,
                footer_text,
            );
            hits.push(Hit {
                rect: (*hit_x, FOOTER_CY - 14, *hit_w, 28),
                kind: *kind,
            });
        }

        let lang_rect = (494, FOOTER_CY - 18, 40, 36);
        let lang_hover = s.hover == Some(HitKind::Language);
        canvas.rounded_rect(
            lang_rect.0,
            lang_rect.1,
            lang_rect.2,
            lang_rect.3,
            12.0,
            card,
        );
        canvas.rounded_rect_ring(
            lang_rect.0,
            lang_rect.1,
            lang_rect.2,
            lang_rect.3,
            12.0,
            1.0,
            if lang_hover { accent } else { button_border },
        );
        draw_language_flag(
            canvas,
            (lang_rect.0 + 8, lang_rect.1 + 10, 24, 16),
            russian,
        );
        hits.push(Hit {
            rect: lang_rect,
            kind: HitKind::Language,
        });

        let hide_hover = s.hover == Some(HitKind::Hide);
        let hide_rect = (544, FOOTER_CY - 20, 92, 40);
        draw_control_box(
            canvas,
            hide_rect,
            if hide_hover { control_bg } else { card },
            if hide_hover { accent } else { button_border },
            false,
            false,
        );
        let hide_label = tr(
            russian,
            if self.widgets_hidden {
                SHOW_BUTTON
            } else {
                HIDE_BUTTON
            },
        );
        let hide_w = fonts
            .measure(FontKind::Bold, hide_label, 13.0)
            .width
            .ceil() as i32;
        fonts.draw_text_centered_v(
            canvas,
            FontKind::Bold,
            hide_label,
            hide_rect.0 + (hide_rect.2 - hide_w) / 2,
            hide_rect.1,
            hide_rect.3,
            13.0,
            footer_text,
        );
        hits.push(Hit {
            rect: hide_rect,
            kind: HitKind::Hide,
        });

        let status_lines = self.settings_status_messages(s);
        let mut status_y = 612;
        for line in status_lines {
            fonts.draw_text_clipped(
                canvas,
                FontKind::Regular,
                &line,
                24,
                status_y,
                SETTINGS_W as i32 - 48,
                11.5,
                invalid_border,
            );
            status_y += 15;
        }

        hits
    }

    fn select_settings_widget(&mut self, index: usize, now: f64) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        if s.selected == Some(index) || index >= s.cfg.widgets.len() {
            return;
        }
        self.entry_done(now);
        if let Some(s) = self.settings.as_mut() {
            s.selected = Some(index);
            let texts = settings_texts(&s.cfg, Some(index));
            s.threshold_text = texts.0;
            s.font_text = texts.1;
            s.text_text = texts.2;
            ensure_settings_selection_visible(s);
            s.threshold_invalid = false;
            s.font_invalid = false;
            s.text_invalid = false;
            s.active = None;
            s.select_all = false;
        }
        self.render_settings();
    }

    fn begin_list_drag(&mut self, win: u32, index: usize, scroll: usize) {
        if let Some(s) = self.settings.as_mut() {
            if index >= s.cfg.widgets.len() {
                return;
            }
            s.list_drag = Some(ListDrag {
                index,
                target: index,
                scroll,
            });
        }
        let _ = self.conn.grab_pointer(
            false,
            win,
            EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            x11rb::CURRENT_TIME,
        );
        let _ = self.conn.flush();
    }

    fn reorder_settings_widget(&mut self, from: usize, to: usize, now: f64) {
        self.entry_done(now);
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if reorder_widgets(&mut s.cfg.widgets, from, to) {
                s.selected = Some(to);
                let texts = settings_texts(&s.cfg, s.selected);
                s.threshold_text = texts.0;
                s.font_text = texts.1;
                s.text_text = texts.2;
                ensure_settings_selection_visible(s);
                s.threshold_invalid = false;
                s.font_invalid = false;
                s.text_invalid = false;
                s.active = None;
                s.select_all = false;
                changed = true;
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn add_widget(&mut self, kind: WidgetType, now: f64) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        if kind != WidgetType::Custom && s.cfg.widgets.iter().any(|w| w.kind == kind) {
            return;
        }
        self.entry_done(now);
        if let Some(s) = self.settings.as_mut() {
            let wc = match kind {
                WidgetType::Temperature => WidgetConfig::temperature_default(),
                WidgetType::Load => WidgetConfig::load_default(),
                WidgetType::Ram => WidgetConfig::ram_default(),
                WidgetType::Network => WidgetConfig::network_default(),
                WidgetType::Custom => WidgetConfig::custom_default(),
            };
            s.cfg.widgets.push(wc);
            s.list_drag = None;
            let index = s.cfg.widgets.len() - 1;
            s.selected = Some(index);
            let texts = settings_texts(&s.cfg, Some(index));
            s.threshold_text = texts.0;
            s.font_text = texts.1;
            s.text_text = texts.2;
            ensure_settings_selection_visible(s);
            s.threshold_invalid = false;
            s.font_invalid = false;
            s.text_invalid = false;
            s.active = None;
            s.select_all = false;
        }
        self.flush_settings_commit(now);
        self.render_settings();
    }

    fn delete_widget(&mut self, index: usize, now: f64) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        if index >= s.cfg.widgets.len() {
            return;
        }
        self.entry_done(now);
        if let Some(s) = self.settings.as_mut() {
            s.list_drag = None;
            s.cfg.widgets.remove(index);
            s.selected = match s.selected {
                Some(selected) if selected == index => {
                    if s.cfg.widgets.is_empty() {
                        None
                    } else {
                        Some(index.min(s.cfg.widgets.len() - 1))
                    }
                }
                Some(selected) if selected > index => Some(selected - 1),
                other => other,
            };
            let texts = settings_texts(&s.cfg, s.selected);
            s.threshold_text = texts.0;
            s.font_text = texts.1;
            s.text_text = texts.2;
            ensure_settings_selection_visible(s);
            s.threshold_invalid = false;
            s.font_invalid = false;
            s.text_invalid = false;
            s.active = None;
            s.select_all = false;
        }
        self.flush_settings_commit(now);
        self.render_settings();
    }

    fn flush_settings_commit(&mut self, now: f64) {
        let Some(cfg) = self.settings.as_ref().map(|s| s.cfg.clone()) else {
            self.pending_commit_at = None;
            return;
        };
        let result = self.save_config_now(&cfg);
        match result {
            Ok(()) => {
                self.pending_commit_at = None;
                if let Some(s) = self.settings.as_mut() {
                    s.save_error = None;
                }
                self.apply_config_to_widgets(now);
            }
            Err(err) => {
                self.pending_commit_at = Some(now + 1.0);
                if let Some(s) = self.settings.as_mut() {
                    s.save_error = Some(err);
                }
            }
        }
    }

    fn has_unsaved_text_settings(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| {
            s.cfg.widgets.len() != self.cfg.widgets.len()
                || s.cfg.widgets.iter().zip(self.cfg.widgets.iter()).any(|(w, c)| {
                    w.kind != c.kind
                        || w.threshold != c.threshold
                        || w.alert_enabled != c.alert_enabled
                        || w.font_size != c.font_size
                        || w.text != c.text
                        || w.sensor != c.sensor
                        || w.ram_unit != c.ram_unit
                        || w.ram_show_unit != c.ram_show_unit
                        || w.network_interface != c.network_interface
                        || w.network_unit != c.network_unit
                        || w.network_show_unit != c.network_show_unit
                        || w.network_arrows != c.network_arrows
                        || w.network_arrow_style != c.network_arrow_style
                })
        })
    }

    fn persist_pending_settings(&mut self) {
        if self.pending_commit_at.is_none() && !self.has_unsaved_text_settings() {
            return;
        }
        if let Some(cfg) = self.settings.as_ref().map(|s| s.cfg.clone()) {
            let _ = self.save_config_now(&cfg);
        }
        self.pending_commit_at = None;
    }

    fn close_settings(&mut self, now: f64) {
        self.close_color_dialog();
        self.close_dropdown();
        self.flush_pending_settings_commit(now);
        if let Some(s) = self.settings.take() {
            self.destroy_window(s.win, s.gc);
            let _ = self.conn.flush();
        }
    }

    fn flush_pending_settings_commit(&mut self, now: f64) {
        if self.pending_commit_at.is_some() || self.has_unsaved_text_settings() {
            self.flush_settings_commit(now);
        }
    }

    fn entry_done(&mut self, now: f64) {
        let was_invalid = self.settings.as_ref().is_some_and(|s| {
            s.threshold_invalid || s.font_invalid || s.text_invalid
        });
        self.flush_pending_settings_commit(now);
        if let Some(s) = self.settings.as_mut() {
            let texts = settings_texts(&s.cfg, s.selected);
            s.threshold_text = texts.0;
            s.font_text = texts.1;
            s.text_text = texts.2;
            if was_invalid {
                s.threshold_invalid = false;
                s.font_invalid = false;
                s.text_invalid = false;
            }
        }
        self.render_settings();
    }

    fn toggle_autostart(&mut self) {
        let enabled =
            core::autostart_enabled(&self.paths.autostart_path, &self.paths.executable_path);
        let result = core::set_autostart(
            &self.paths.autostart_path,
            !enabled,
            &self.paths.executable_path,
        );
        if let Some(s) = self.settings.as_mut() {
            match result {
                Ok(()) => s.autostart_error = None,
                Err(err) => s.autostart_error = Some(err.to_string()),
            }
        }
        self.render_settings();
    }

    fn toggle_language(&mut self) {
        self.russian = !self.russian;
        let language = if self.russian {
            core::LANGUAGE_RU
        } else {
            core::LANGUAGE_EN
        };
        let mut cfg = self.cfg.clone();
        cfg.language = Some(language.to_string());
        let result = self.save_config_now(&cfg);
        let save_error = match result {
            Ok(()) => {
                if let Some(s) = self.settings.as_mut() {
                    s.cfg.language = self.cfg.language.clone();
                }
                None
            }
            Err(err) => Some(err),
        };
        let russian = self.russian;
        let widget_title = tr(russian, APP_TITLE);
        let widget_wins: Vec<u32> = self.widgets.iter().map(|w| w.win).collect();
        for win in widget_wins {
            self.set_wm_props(win, "health-widget", widget_title, None);
        }
        if let Some(s) = self.settings.as_mut() {
            if let Some(err) = save_error {
                s.save_error = Some(err);
            }
        }
        if let Some(win) = self.settings.as_ref().map(|s| s.win) {
            self.set_wm_props(
                win,
                "health-widget",
                tr(russian, SETTINGS_TITLE),
                None,
            );
        }
        let count = self.widgets.len().min(self.cfg.widgets.len());
        for i in 0..count {
            if self.cfg.widgets[i].kind != WidgetType::Network {
                continue;
            }
            let wc = self.cfg.widgets[i].clone();
            let rates = self.widgets[i].last_network_rates;
            let text = core::format_network_speed(
                rates,
                wc.network_unit,
                wc.network_show_unit,
                wc.network_arrows,
                wc.network_arrow_style,
            );
            let changed = self.widgets[i].last_text != text;
            self.widgets[i].last_text = text;
            if changed {
                self.redraw_widget(i);
            }
        }
        self.render_settings();
    }

    fn finish_drag_before_settings(&mut self) {
        if let Some(idx) = self.widgets.iter().position(|w| w.dragging) {
            let moved = self.widgets[idx].drag_moved;
            let indices: Vec<usize> = if self.cfg.grouped {
                (0..self.widgets.len()).collect()
            } else {
                vec![idx]
            };
            self.cancel_drag();
            if moved {
                let now = self.start.elapsed().as_secs_f64();
                self.persist_positions_now(&indices, now);
            }
        }
    }

    fn toggle_global_flag(&mut self, which: usize) {
        let mut cfg = self.cfg.clone();
        if which == 0 {
            cfg.grouped = !cfg.grouped;
        } else if which == 1 {
            cfg.move_locked = !cfg.move_locked;
        }
        match self.save_config_now(&cfg) {
            Ok(()) => {
                let (grouped, locked) = (self.cfg.grouped, self.cfg.move_locked);
                if let Some(s) = self.settings.as_mut() {
                    s.cfg.grouped = grouped;
                    s.cfg.move_locked = locked;
                }
            }
            Err(err) => eprintln!("health-widget: cannot save config: {}", err),
        }
    }

    fn show_dropdown(
        &mut self,
        mode: DropdownMode,
        options: Vec<(String, String)>,
        selected: String,
        anchor_x: i32,
        anchor_y: i32,
        width: u32,
        prefer_above: bool,
    ) {
        if options.is_empty() {
            return;
        }
        let visible_rows = options.len().min(10);
        let height = (visible_rows as u32) * 30 + 8;
        let monitors = self.monitor_rects();
        let (mx, my, mw, mh) = monitors.first().copied().unwrap_or((0, 0, self.screen_w, self.screen_h));
        let x = anchor_x.min(mx + mw - width as i32).max(mx);
        let mut y = if prefer_above {
            dropdown_above_top(anchor_y, height as i32)
        } else {
            anchor_y
        };
        if prefer_above {
            if y < my {
                y = anchor_y + 4;
            }
        } else if y + height as i32 > my + mh {
            y = anchor_y - height as i32 - 4;
        }
        y = y.min(my + mh - height as i32).max(my);
        self.close_dropdown_noredraw();
        let events = EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::KEY_PRESS;
        let (win, gc, _depth) = self.create_window(x, y, width, height, true, false, events);
        let state = DropdownState {
            win,
            gc,
            width,
            height,
            mode,
            options,
            selected,
            scroll: 0,
            hover: None,
            buffer: Vec::new(),
        };
        self.dropdown = Some(state);
        self.render_dropdown();
        let _ = self.conn.map_window(win);
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
        );
        let _ = self.conn.grab_pointer(
            false,
            win,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            x11rb::CURRENT_TIME,
        );
        let _ = self.conn.flush();
    }

    fn open_dropdown(&mut self, hit: HitKind) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        let Some(wc) = s.selected.and_then(|i| s.cfg.widgets.get(i)) else {
            return;
        };
        let kind = wc.kind;
        let win = s.win;
        let sensors = s.sensors.clone();
        let load_sensors = s.load_sensors.clone();
        let network_interfaces = s.network_interfaces.clone();
        let russian = self.russian;
        let (sx, sy) = self.window_root_pos(win);
        let mut options: Vec<(String, String)> = Vec::new();
        let (mode, selected, anchor_y) = match (kind, hit) {
            (WidgetType::Temperature, HitKind::Sensor) => {
                let auto_key = core::auto_sensor_key(&sensors);
                let auto_label = match auto_key {
                    Some(key) => format!("{} ({})", tr(russian, AUTO_OPTION), key),
                    None => tr(russian, AUTO_OPTION).to_string(),
                };
                options.push(("auto".to_string(), auto_label));
                for sensor in &sensors {
                    options.push((sensor.key.clone(), sensor_label(sensor, russian)));
                }
                (
                    DropdownMode::Sensor,
                    wc.sensor.clone(),
                    sy + 83 + FIELD_H + 2,
                )
            }
            (WidgetType::Load, HitKind::Sensor) => {
                options.push((
                    "auto".to_string(),
                    load_sensor_label("auto", russian),
                ));
                for key in &load_sensors {
                    if key != "auto" {
                        options.push((key.clone(), load_sensor_label(key, russian)));
                    }
                }
                (
                    DropdownMode::Sensor,
                    wc.sensor.clone(),
                    sy + 83 + FIELD_H + 2,
                )
            }
            (WidgetType::Ram, HitKind::Unit) => {
                options.push((
                    "mb".to_string(),
                    tr(russian, RAM_MB_OPTION).to_string(),
                ));
                options.push((
                    "gb".to_string(),
                    tr(russian, RAM_GB_OPTION).to_string(),
                ));
                (
                    DropdownMode::RamUnit,
                    wc.ram_unit.as_str().to_string(),
                    sy + RAM_UNIT_Y + FIELD_H + 2,
                )
            }
            (WidgetType::Network, HitKind::NetworkInterface) => {
                for interface in &network_interfaces {
                    options.push((
                        interface.name.clone(),
                        network_interface_option_label(interface, russian),
                    ));
                }
                let current = wc.network_interface.trim();
                if !current.is_empty()
                    && !options.iter().any(|(key, _)| key == current)
                {
                    options.insert(
                        0,
                        (
                            current.to_string(),
                            network_unavailable_interface_label(current, russian),
                        ),
                    );
                }
                (
                    DropdownMode::NetworkInterface,
                    current.to_string(),
                    sy + NETWORK_INTERFACE_Y + FIELD_H + 2,
                )
            }
            (WidgetType::Network, HitKind::NetworkUnit) => {
                options.push((
                    "mbit".to_string(),
                    tr(russian, NETWORK_MBIT_OPTION).to_string(),
                ));
                options.push((
                    "mbyte".to_string(),
                    tr(russian, NETWORK_MBYTE_OPTION).to_string(),
                ));
                (
                    DropdownMode::NetworkUnit,
                    wc.network_unit.as_str().to_string(),
                    sy + NETWORK_UNIT_Y + FIELD_H + 2,
                )
            }
            (WidgetType::Network, HitKind::ArrowStyle) if wc.network_arrows => {
                for style in ARROW_STYLES {
                    options.push((style.as_str().to_string(), style.pair()));
                }
                (
                    DropdownMode::ArrowStyle,
                    wc.network_arrow_style.as_str().to_string(),
                    sy + NETWORK_ARROW_STYLE_Y + FIELD_H + 2,
                )
            }
            _ => return,
        };
        self.show_dropdown(
            mode,
            options,
            selected,
            sx + FIELD_X,
            anchor_y,
            FIELD_W as u32,
            false,
        );
    }

    fn open_add_dropdown(&mut self) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        let mut options = Vec::new();
        if !s.cfg.widgets.iter().any(|w| w.kind == WidgetType::Temperature) {
            options.push((
                "temperature".to_string(),
                tr(self.russian, TEMP_WIDGET_NAME).to_string(),
            ));
        }
        if !s.cfg.widgets.iter().any(|w| w.kind == WidgetType::Load) {
            options.push((
                "load".to_string(),
                tr(self.russian, LOAD_WIDGET_NAME).to_string(),
            ));
        }
        if !s.cfg.widgets.iter().any(|w| w.kind == WidgetType::Ram) {
            options.push((
                "ram".to_string(),
                tr(self.russian, RAM_WIDGET_NAME).to_string(),
            ));
        }
        if !s.cfg.widgets.iter().any(|w| w.kind == WidgetType::Network) {
            options.push((
                "network".to_string(),
                tr(self.russian, NETWORK_WIDGET_NAME).to_string(),
            ));
        }
        options.push((
            "custom".to_string(),
            tr(self.russian, CUSTOM_WIDGET_NAME).to_string(),
        ));
        let (sx, sy) = self.window_root_pos(s.win);
        let width = 220u32;
        self.show_dropdown(
            DropdownMode::AddWidget,
            options,
            String::new(),
            sx + ADD_BUTTON_RECT.0 + ADD_BUTTON_RECT.2 - width as i32,
            sy + ADD_BUTTON_RECT.1,
            width,
            true,
        );
    }

    fn close_dropdown_noredraw(&mut self) {
        if let Some(dropdown) = self.dropdown.take() {
            let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
            self.destroy_window(dropdown.win, dropdown.gc);
            let _ = self.conn.flush();
        }
    }

    fn close_dropdown(&mut self) {
        self.close_dropdown_noredraw();
        self.render_settings();
    }

    fn render_dropdown(&mut self) {
        let Some(dropdown) = self.dropdown.as_ref() else {
            return;
        };
        let mut canvas = Canvas::new(dropdown.width, dropdown.height);
        canvas.fill(Color::rgb(255, 255, 255));
        canvas.rounded_rect(
            0,
            0,
            dropdown.width as i32,
            dropdown.height as i32,
            10.0,
            Color::rgb(255, 255, 255),
        );
        canvas.rounded_rect_ring(
            0,
            0,
            dropdown.width as i32,
            dropdown.height as i32,
            10.0,
            1.0,
            Color::rgb(0x64, 0x74, 0x8B),
        );
        let visible = dropdown.options.len().min(10);
        let scroll = dropdown
            .scroll
            .min(dropdown.options.len().saturating_sub(visible));
        for (index, (_key, label)) in dropdown
            .options
            .iter()
            .enumerate()
            .skip(scroll)
            .take(visible)
        {
            let row = index - scroll;
            let y = 4 + row as i32 * 30;
            if dropdown.hover == Some(row) {
                canvas.rounded_rect(4, y, dropdown.width as i32 - 8, 28, 5.0, Color::rgb(0xDB, 0xEA, 0xFE));
            }
            if !dropdown.selected.is_empty() && dropdown.options[index].0 == dropdown.selected {
                canvas.rounded_rect(7, y + 8, 3, 12, 1.5, Color::rgb(0x1D, 0x4E, 0xD8));
            }
            self.fonts.draw_text_clipped(
                &mut canvas,
                FontKind::Regular,
                label,
                18,
                y + 7,
                dropdown.width as i32 - 26,
                13.0,
                Color::rgb(0x1E, 0x29, 0x3B),
            );
        }
        let bytes = canvas.to_x11_bytes(false);
        self.upload(dropdown.win, dropdown.gc, self.root_depth, dropdown.width, dropdown.height, &bytes);
        let _ = self.conn.flush();
        if let Some(dropdown) = self.dropdown.as_mut() {
            dropdown.buffer = bytes;
        }
    }

    fn choose_dropdown(&mut self, key: &str, now: f64) {
        let mode = self.dropdown.as_ref().map(|d| d.mode);
        self.close_dropdown_noredraw();
        match mode {
            Some(DropdownMode::AddWidget) => {
                let kind = match key {
                    "temperature" => Some(WidgetType::Temperature),
                    "load" => Some(WidgetType::Load),
                    "ram" => Some(WidgetType::Ram),
                    "network" => Some(WidgetType::Network),
                    "custom" => Some(WidgetType::Custom),
                    _ => None,
                };
                if let Some(kind) = kind {
                    self.add_widget(kind, now);
                } else {
                    self.render_settings();
                }
            }
            Some(DropdownMode::Sensor) => self.select_sensor(key, now),
            Some(DropdownMode::RamUnit) => self.select_ram_unit(key, now),
            Some(DropdownMode::NetworkInterface) => {
                self.select_network_interface(key, now)
            }
            Some(DropdownMode::NetworkUnit) => self.select_network_unit(key, now),
            Some(DropdownMode::ArrowStyle) => self.select_arrow_style(key, now),
            None => {}
        }
    }

    fn select_sensor(&mut self, key: &str, now: f64) {
        self.close_dropdown_noredraw();
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s
                .selected
                .and_then(|i| s.cfg.widgets.get_mut(i))
            {
                if matches!(w.kind, WidgetType::Temperature | WidgetType::Load) {
                    let sensor = if w.kind == WidgetType::Load {
                        core::normalize_load_sensor(key).unwrap_or_else(|| "auto".to_string())
                    } else {
                        key.to_string()
                    };
                    if w.sensor != sensor {
                        w.sensor = sensor;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn select_ram_unit(&mut self, key: &str, now: f64) {
        self.close_dropdown_noredraw();
        let Some(unit) = core::RamUnit::parse(key) else {
            self.render_settings();
            return;
        };
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if w.kind == WidgetType::Ram && w.ram_unit != unit {
                    w.ram_unit = unit;
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn toggle_show_units(&mut self, now: f64) {
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                match w.kind {
                    WidgetType::Ram => {
                        w.ram_show_unit = !w.ram_show_unit;
                        changed = true;
                    }
                    WidgetType::Network => {
                        w.network_show_unit = !w.network_show_unit;
                        changed = true;
                    }
                    WidgetType::Temperature | WidgetType::Load | WidgetType::Custom => {}
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn select_network_interface(&mut self, key: &str, now: f64) {
        let Some(interface) = core::normalize_network_interface(key) else {
            self.render_settings();
            return;
        };
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if w.kind == WidgetType::Network && w.network_interface != interface {
                    w.network_interface = interface;
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn select_network_unit(&mut self, key: &str, now: f64) {
        let Some(unit) = core::NetworkUnit::parse(key) else {
            self.render_settings();
            return;
        };
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if w.kind == WidgetType::Network && w.network_unit != unit {
                    w.network_unit = unit;
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn select_arrow_style(&mut self, key: &str, now: f64) {
        let Some(style) = core::ArrowStyle::parse(key) else {
            self.render_settings();
            return;
        };
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if w.kind == WidgetType::Network
                    && w.network_arrows
                    && w.network_arrow_style != style
                {
                    w.network_arrow_style = style;
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn toggle_network_arrows(&mut self, now: f64) {
        let mut changed = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if w.kind == WidgetType::Network {
                    w.network_arrows = !w.network_arrows;
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn toggle_alert_enabled(&mut self, now: f64) {
        self.entry_done(now);
        let mut changed = false;
        let mut disabled = false;
        if let Some(s) = self.settings.as_mut() {
            if let Some(w) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                if matches!(
                    w.kind,
                    WidgetType::Temperature | WidgetType::Load | WidgetType::Ram
                ) {
                    w.alert_enabled = !w.alert_enabled;
                    changed = true;
                    disabled = !w.alert_enabled;
                }
            }
            if changed && disabled {
                s.active = None;
                s.select_all = false;
            }
        }
        if changed {
            self.flush_settings_commit(now);
        }
        self.render_settings();
    }

    fn open_color_dialog(&mut self, target: ColorTarget) {
        if self.settings.is_none() {
            return;
        }
        self.close_color_dialog();
        let (hex, title) = {
            let s = self.settings.as_ref().unwrap();
            let Some(wc) = s.selected.and_then(|i| s.cfg.widgets.get(i)) else {
                return;
            };
            let hex = match target {
                ColorTarget::Normal => wc.normal_color.clone(),
                ColorTarget::Alert => wc.alert_color.clone(),
            };
            let title = match target {
                ColorTarget::Normal => tr(self.russian, CHOOSE_NORMAL_COLOR),
                ColorTarget::Alert => tr(self.russian, CHOOSE_ALERT_COLOR),
            };
            (hex, title)
        };
        let swin = self.settings.as_ref().unwrap().win;
        let (sx, sy) = self.window_root_pos(swin);
        let width = 316u32;
        let height = 276u32;
        let monitors = self.monitor_rects();
        let (mx, my, mw, mh) = monitors.first().copied().unwrap_or((0, 0, self.screen_w, self.screen_h));
        let x = (sx + (SETTINGS_W as i32 - width as i32) / 2)
            .min(mx + mw - width as i32)
            .max(mx);
        let y = (sy + (SETTINGS_H as i32 - height as i32) / 2)
            .min(my + mh - height as i32)
            .max(my);
        let events = EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::KEY_PRESS
            | EventMask::FOCUS_CHANGE;
        let (win, gc, _depth) = self.create_window(x, y, width, height, true, false, events);
        self.color_dialog = Some(ColorDialogState {
            win,
            gc,
            width,
            height,
            buffer: Vec::new(),
            target,
            hex: hex.to_lowercase(),
            select_all: true,
            hits: Vec::new(),
        });
        self.dialog_title = title.to_string();
        self.render_color_dialog();
        let _ = self.conn.map_window(win);
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
        );
        let _ = self.conn.set_input_focus(
            x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
            win,
            x11rb::CURRENT_TIME,
        );
        let _ = self.conn.flush();
    }

    fn close_color_dialog(&mut self) {
        if let Some(dialog) = self.color_dialog.take() {
            self.destroy_window(dialog.win, dialog.gc);
            let _ = self.conn.flush();
            if let Some(s) = self.settings.as_ref() {
                let win = s.win;
                let _ = self.conn.set_input_focus(
                    x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
                    win,
                    x11rb::CURRENT_TIME,
                );
            }
        }
    }

    fn render_color_dialog(&mut self) {
        let Some(dialog) = self.color_dialog.as_ref() else {
            return;
        };
        let title = self.dialog_title.clone();
        let fonts = &self.fonts;
        let mut canvas = Canvas::new(dialog.width, dialog.height);
        canvas.fill(Color::rgb(0xF3, 0xF6, 0xFB));
        canvas.rounded_rect_ring(
            0,
            0,
            dialog.width as i32,
            dialog.height as i32,
            10.0,
            1.0,
            Color::rgb(0x64, 0x74, 0x8B),
        );
        fonts.draw_text(
            &mut canvas,
            FontKind::Bold,
            &title,
            16,
            14,
            14.0,
            Color::rgb(0x1E, 0x29, 0x3B),
        );
        let valid = is_valid_hex(&dialog.hex);
        let entry_rect = (16, 44, 284, 40);
        canvas.rounded_rect(
            entry_rect.0,
            entry_rect.1,
            entry_rect.2,
            entry_rect.3,
            10.0,
            Color::rgb(255, 255, 255),
        );
        canvas.rounded_rect_ring(
            entry_rect.0,
            entry_rect.1,
            entry_rect.2,
            entry_rect.3,
            10.0,
            1.0,
            if valid {
                Color::rgb(0x1D, 0x4E, 0xD8)
            } else {
                Color::rgb(0xB9, 0x1C, 0x1C)
            },
        );
        fonts.draw_text_centered_v(
            &mut canvas,
            FontKind::MonoBold,
            &dialog.hex,
            16 + 12,
            44,
            40,
            14.0,
            Color::rgb(0x1E, 0x29, 0x3B),
        );

        let mut hits = Vec::new();
        let swatch = 26i32;
        let gap = 8i32;
        let start_y = 98;
        for (index, hex) in PALETTE.iter().enumerate() {
            let col = (index % 8) as i32;
            let row = (index / 8) as i32;
            let sx = 16 + col * (swatch + gap);
            let sy = start_y + row * (swatch + gap);
            canvas.rounded_rect(sx, sy, swatch, swatch, 6.0, Color::from_hex(hex));
            canvas.rounded_rect_ring(
                sx,
                sy,
                swatch,
                swatch,
                6.0,
                1.0,
                Color::rgb(0x64, 0x74, 0x8B),
            );
            hits.push(DialogHit {
                rect: (sx, sy, swatch, swatch),
                action: DialogHitAction::Swatch((*hex).to_string()),
            });
        }
        let ok_rect = (212, 226, 88, 34);
        let cancel_rect = (112, 226, 88, 34);
        canvas.rounded_rect(
            cancel_rect.0,
            cancel_rect.1,
            cancel_rect.2,
            cancel_rect.3,
            10.0,
            Color::rgb(255, 255, 255),
        );
        canvas.rounded_rect_ring(
            cancel_rect.0,
            cancel_rect.1,
            cancel_rect.2,
            cancel_rect.3,
            10.0,
            1.0,
            Color::rgb(0x64, 0x74, 0x8B),
        );
        fonts.draw_text_centered_v(
            &mut canvas,
            FontKind::Bold,
            tr(self.russian, CANCEL),
            cancel_rect.0 + 16,
            cancel_rect.1,
            cancel_rect.3,
            13.0,
            Color::rgb(0x1E, 0x29, 0x3B),
        );
        hits.push(DialogHit {
            rect: cancel_rect,
            action: DialogHitAction::Cancel,
        });
        canvas.rounded_rect(
            ok_rect.0,
            ok_rect.1,
            ok_rect.2,
            ok_rect.3,
            10.0,
            if valid {
                Color::rgb(0x1D, 0x4E, 0xD8)
            } else {
                Color::rgb(0x94, 0xA3, 0xB8)
            },
        );
        fonts.draw_text_centered_v(
            &mut canvas,
            FontKind::Bold,
            tr(self.russian, OK),
            ok_rect.0 + 32,
            ok_rect.1,
            ok_rect.3,
            13.0,
            Color::rgb(255, 255, 255),
        );
        hits.push(DialogHit {
            rect: ok_rect,
            action: DialogHitAction::Ok,
        });
        let bytes = canvas.to_x11_bytes(false);
        self.upload(
            dialog.win,
            dialog.gc,
            self.root_depth,
            dialog.width,
            dialog.height,
            &bytes,
        );
        let _ = self.conn.flush();
        if let Some(dialog) = self.color_dialog.as_mut() {
            dialog.buffer = bytes;
            dialog.hits = hits;
        }
    }
}

// Helper needed because ColorDialogState is dropped manually in apply_color_dialog.
impl App {
    fn finish_color_dialog(&mut self, now: f64) {
        let Some(dialog) = self.color_dialog.as_ref() else {
            return;
        };
        if !is_valid_hex(&dialog.hex) {
            return;
        }
        let target = dialog.target;
        let hex = dialog.hex.to_lowercase();
        let win = dialog.win;
        let gc = dialog.gc;
        if let Some(s) = self.settings.as_mut() {
            if let Some(wc) = s.selected.and_then(|i| s.cfg.widgets.get_mut(i)) {
                match target {
                    ColorTarget::Normal => wc.normal_color = hex,
                    ColorTarget::Alert => wc.alert_color = hex,
                }
            }
        }
        self.color_dialog = None;
        self.destroy_window(win, gc);
        let _ = self.conn.flush();
        if let Some(s) = self.settings.as_ref() {
            let swin = s.win;
            let _ = self.conn.set_input_focus(
                x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
                swin,
                x11rb::CURRENT_TIME,
            );
        }
        self.flush_settings_commit(now);
        self.render_settings();
    }
}

fn draw_text_mid(
    canvas: &mut Canvas,
    fonts: &Fonts,
    kind: FontKind,
    text: &str,
    x: i32,
    center_y: i32,
    px: f32,
    color: Color,
) {
    fonts.draw_text_centered_v(canvas, kind, text, x, center_y - 10, 20, px, color);
}

fn draw_text_right_mid(
    canvas: &mut Canvas,
    fonts: &Fonts,
    kind: FontKind,
    text: &str,
    right_x: i32,
    center_y: i32,
    px: f32,
    color: Color,
) {
    let width = fonts.measure(kind, text, px).width.ceil() as i32;
    draw_text_mid(canvas, fonts, kind, text, right_x - width, center_y, px, color);
}

fn draw_text_clipped_mid(
    canvas: &mut Canvas,
    fonts: &Fonts,
    kind: FontKind,
    text: &str,
    x: i32,
    center_y: i32,
    max_width: i32,
    px: f32,
    color: Color,
) {
    let height = fonts.measure(kind, text, px).height.ceil() as i32;
    fonts.draw_text_clipped(canvas, kind, text, x, center_y - height / 2, max_width, px, color);
}

fn draw_checkbox(canvas: &mut Canvas, x: i32, y: i32, checked: bool, hovered: bool) {
    let white = Color::rgb(255, 255, 255);
    let accent = Color::rgb(0x25, 0x63, 0xEB);
    if checked {
        canvas.rounded_rect(x, y, 18, 18, 5.0, accent);
        canvas.rounded_rect(x + 4, y + 9, 4, 2, 1.0, white);
        canvas.rounded_rect(x + 7, y + 11, 4, 2, 1.0, white);
        canvas.rounded_rect(x + 10, y + 9, 3, 2, 1.0, white);
        canvas.rounded_rect(x + 12, y + 7, 3, 2, 1.0, white);
    } else {
        canvas.rounded_rect(x, y, 18, 18, 5.0, white);
        canvas.rounded_rect_ring(
            x,
            y,
            18,
            18,
            5.0,
            1.4,
            if hovered {
                accent
            } else {
                Color::rgb(0xC5, 0xCF, 0xDD)
            },
        );
    }
}

fn draw_widget_icon(canvas: &mut Canvas, kind: WidgetType, x: i32, y: i32) {
    match kind {
        WidgetType::Temperature => {
            canvas.rounded_rect(x, y, 24, 24, 7.0, Color::rgb(0xFF, 0xEE, 0xE6));
            let color = Color::rgb(0xE8, 0x59, 0x3A);
            canvas.rounded_rect(x + 10, y + 5, 4, 11, 2.0, color);
            canvas.circle(x as f32 + 12.0, y as f32 + 18.0, 3.6, color);
            canvas.circle(x as f32 + 12.0, y as f32 + 18.0, 1.5, Color::rgb(0xFF, 0xEE, 0xE6));
        }
        WidgetType::Load => {
            canvas.rounded_rect(x, y, 24, 24, 7.0, Color::rgb(0xEA, 0xF2, 0xFF));
            let color = Color::rgb(0x25, 0x63, 0xEB);
            canvas.rounded_rect(x + 5, y + 13, 3, 6, 1.5, color);
            canvas.rounded_rect(x + 10, y + 9, 3, 10, 1.5, color);
            canvas.rounded_rect(x + 15, y + 6, 3, 13, 1.5, color);
        }
        WidgetType::Ram => {
            canvas.rounded_rect(x, y, 24, 24, 7.0, Color::rgb(0xE7, 0xF8, 0xF0));
            let color = Color::rgb(0x0F, 0x9D, 0x62);
            canvas.rounded_rect_ring(x + 6, y + 7, 12, 10, 2.5, 1.5, color);
            for offset in [8, 11, 14] {
                canvas.rounded_rect(x + offset, y + 5, 2, 2, 1.0, color);
                canvas.rounded_rect(x + offset, y + 17, 2, 2, 1.0, color);
            }
        }
        WidgetType::Network => {
            canvas.rounded_rect(x, y, 24, 24, 7.0, Color::rgb(0xE6, 0xF6, 0xFF));
            let color = Color::rgb(0x02, 0x84, 0xC7);
            canvas.rounded_rect(x + 7, y + 5, 2, 10, 1.0, color);
            canvas.rounded_rect(x + 5, y + 13, 6, 2, 1.0, color);
            canvas.rounded_rect(x + 15, y + 9, 2, 10, 1.0, color);
            canvas.rounded_rect(x + 13, y + 9, 6, 2, 1.0, color);
        }
        WidgetType::Custom => {
            canvas.rounded_rect(x, y, 24, 24, 7.0, Color::rgb(0xEF, 0xEE, 0xFF));
            canvas.rounded_rect(x + 9, y + 5, 6, 2, 1.0, Color::rgb(0x6D, 0x5B, 0xD0));
            canvas.rounded_rect(x + 11, y + 7, 2, 12, 1.0, Color::rgb(0x6D, 0x5B, 0xD0));
        }
    }
}

fn draw_control_box(
    canvas: &mut Canvas,
    rect: Rect,
    bg: Color,
    border_color: Color,
    _invalid: bool,
    _hover: bool,
) {
    canvas.rounded_rect(rect.0, rect.1, rect.2, rect.3, 11.0, bg);
    canvas.rounded_rect_ring(rect.0, rect.1, rect.2, rect.3, 11.0, 1.0, border_color);
}

fn draw_unit(
    canvas: &mut Canvas,
    right_x: i32,
    control_y: i32,
    unit: &str,
    bg: Color,
    color: Color,
    fonts: &Fonts,
) {
    let width = fonts.measure(FontKind::Bold, unit, 12.0).width.ceil() as i32 + 16;
    let x = right_x - width;
    let y = control_y + (FIELD_H - 26) / 2;
    canvas.rounded_rect(x, y, width, 26, 8.0, bg);
    fonts.draw_text_centered_v(
        canvas,
        FontKind::Bold,
        unit,
        x + 8,
        y,
        26,
        12.0,
        color,
    );
}

fn draw_language_flag(canvas: &mut Canvas, rect: Rect, russian: bool) {
    let (x, y, w, h) = rect;
    let white = Color::rgb(255, 255, 255);
    canvas.rounded_rect(x, y, w, h, 3.0, white);
    if russian {
        let inner_w = w - 2;
        let band = (h - 2) / 3;
        canvas.rounded_rect(x + 1, y + 1 + band, inner_w, band, 0.0, Color::rgb(0x00, 0x39, 0xA6));
        canvas.rounded_rect(
            x + 1,
            y + 1 + band * 2,
            inner_w,
            h - 2 - band * 2,
            0.0,
            Color::rgb(0xD5, 0x2B, 0x1E),
        );
    } else {
        let inner_w = w - 2;
        let stripe_h = 2;
        let red = Color::rgb(0xB2, 0x22, 0x34);
        for i in 0..5 {
            let sy = y + 1 + i * (stripe_h + 1) + i / 2;
            if sy + stripe_h <= y + h - 1 {
                canvas.rounded_rect(x + 1, sy, inner_w, stripe_h, 0.0, red);
            }
        }
        let canton_w = 11;
        let canton_h = 9;
        canvas.rounded_rect(
            x + 1,
            y + 1,
            canton_w,
            canton_h,
            0.0,
            Color::rgb(0x3C, 0x3B, 0x6E),
        );
        for row in 0..2 {
            for col in 0..3 {
                canvas.rounded_rect(
                    x + 3 + col * 3,
                    y + 3 + row * 3,
                    1,
                    1,
                    0.0,
                    white,
                );
            }
        }
    }
}

fn draw_color_button(
    canvas: &mut Canvas,
    rect: Rect,
    hex: &str,
    hover: bool,
    bg: Color,
    border: Color,
    focus: Color,
    fonts: &Fonts,
) {
    canvas.rounded_rect(rect.0, rect.1, rect.2, rect.3, 11.0, bg);
    canvas.rounded_rect_ring(
        rect.0,
        rect.1,
        rect.2,
        rect.3,
        11.0,
        1.0,
        if hover { focus } else { border },
    );
    let swatch_color = Color::from_hex(hex);
    let cx = rect.0 as f32 + 22.0;
    let cy = rect.1 as f32 + rect.3 as f32 / 2.0;
    canvas.circle(cx, cy, 10.0, swatch_color);
    canvas.circle_ring(cx, cy, 10.0, 1.2, Color::rgb(0xC9, 0xD3, 0xE0));
    fonts.draw_text_centered_v(
        canvas,
        FontKind::Regular,
        "▾",
        rect.0 + rect.2 - 22,
        rect.1,
        rect.3,
        13.0,
        Color::rgb(0x64, 0x74, 0x8B),
    );
}

fn ram_unit_label(unit: core::RamUnit, russian: bool) -> String {
    match unit {
        core::RamUnit::Mb => tr(russian, RAM_MB_OPTION).to_string(),
        core::RamUnit::Gb => tr(russian, RAM_GB_OPTION).to_string(),
    }
}

fn network_unit_label(unit: core::NetworkUnit, russian: bool) -> String {
    match unit {
        core::NetworkUnit::Mbit => tr(russian, NETWORK_MBIT_OPTION).to_string(),
        core::NetworkUnit::Mbyte => tr(russian, NETWORK_MBYTE_OPTION).to_string(),
    }
}

fn widget_list_label(wc: &WidgetConfig, russian: bool) -> String {
    match wc.kind {
        WidgetType::Temperature => tr(russian, TEMP_WIDGET_NAME).to_string(),
        WidgetType::Load => tr(russian, LOAD_WIDGET_NAME).to_string(),
        WidgetType::Ram => tr(russian, RAM_WIDGET_NAME).to_string(),
        WidgetType::Network => tr(russian, NETWORK_WIDGET_NAME).to_string(),
        WidgetType::Custom => format!("{}: {}", tr(russian, CUSTOM_WIDGET_NAME), wc.text),
    }
}

fn network_interface_kind_label(kind: core::InterfaceKind, russian: bool) -> &'static str {
    match kind {
        core::InterfaceKind::Wifi => tr(russian, NETWORK_INTERFACE_WIFI),
        core::InterfaceKind::Wired => tr(russian, NETWORK_INTERFACE_WIRED),
        core::InterfaceKind::Other => tr(russian, NETWORK_INTERFACE_OTHER),
    }
}

fn network_interface_option_label(interface: &core::NetworkInterface, russian: bool) -> String {
    format!(
        "{} — {}",
        network_interface_kind_label(interface.kind, russian),
        interface.name
    )
}

fn network_unavailable_interface_label(name: &str, russian: bool) -> String {
    format!(
        "{} — {}",
        tr(russian, NETWORK_INTERFACE_OTHER),
        name
    )
}

fn network_interface_display(
    wc: &WidgetConfig,
    interfaces: &[core::NetworkInterface],
    russian: bool,
) -> String {
    let name = wc.network_interface.trim();
    if name.is_empty() {
        return tr(russian, NETWORK_NO_INTERFACES).to_string();
    }
    if let Some(interface) = interfaces.iter().find(|i| i.name == name) {
        network_interface_option_label(interface, russian)
    } else {
        network_unavailable_interface_label(name, russian)
    }
}

fn settings_texts(cfg: &Config, selected: Option<usize>) -> (String, String, String) {
    match selected.and_then(|i| cfg.widgets.get(i)) {
        Some(w) => (
            if matches!(w.kind, WidgetType::Custom | WidgetType::Network) {
                String::new()
            } else {
                format_number(w.threshold)
            },
            w.font_size.to_string(),
            if w.kind == WidgetType::Custom {
                w.text.clone()
            } else {
                String::new()
            },
        ),
        None => (String::new(), String::new(), String::new()),
    }
}

fn parse_custom_text(text: &str) -> Option<String> {
    let len = text.chars().count();
    if (core::CUSTOM_TEXT_MIN..=core::CUSTOM_TEXT_MAX).contains(&len) {
        Some(text.to_string())
    } else {
        None
    }
}

fn settings_fields(cfg: &Config, selected: Option<usize>) -> Vec<Field> {
    match selected.and_then(|i| cfg.widgets.get(i)) {
        Some(wc) => match wc.kind {
            WidgetType::Custom => vec![Field::Text, Field::Font],
            WidgetType::Network => vec![Field::Font],
            WidgetType::Temperature | WidgetType::Load | WidgetType::Ram => {
                if wc.alert_enabled {
                    vec![Field::Threshold, Field::Font]
                } else {
                    vec![Field::Font]
                }
            }
        },
        None => Vec::new(),
    }
}

fn next_field(current: Option<Field>, fields: &[Field]) -> Option<Field> {
    if fields.is_empty() {
        return None;
    }
    match current {
        Some(field) => {
            let pos = fields.iter().position(|f| *f == field).unwrap_or(fields.len() - 1);
            Some(fields[(pos + 1) % fields.len()])
        }
        None => fields.first().copied(),
    }
}

fn reorder_widgets(widgets: &mut Vec<WidgetConfig>, from: usize, to: usize) -> bool {
    let len = widgets.len();
    if from >= len || to >= len || from == to {
        return false;
    }
    let widget = widgets.remove(from);
    widgets.insert(to, widget);
    true
}

fn list_drag_target(local_y: i32, scroll: usize, count: usize) -> Option<usize> {
    if count == 0 || scroll >= count {
        return None;
    }
    let slot = if local_y < LIST_Y {
        0
    } else {
        ((local_y - LIST_Y) / LIST_ROW_H).max(0) as usize
    };
    let visible = LIST_VISIBLE_ROWS.min(count - scroll);
    if visible == 0 {
        return None;
    }
    Some(scroll + slot.min(visible - 1))
}

fn ensure_settings_selection_visible(s: &mut SettingsState) {
    if let Some(index) = s.selected {
        if index < s.list_scroll {
            s.list_scroll = index;
        } else if index >= s.list_scroll + LIST_VISIBLE_ROWS {
            s.list_scroll = index + 1 - LIST_VISIBLE_ROWS;
        }
    }
    let max_scroll = s.cfg.widgets.len().saturating_sub(LIST_VISIBLE_ROWS);
    s.list_scroll = s.list_scroll.min(max_scroll);
}

fn initial_position_avoiding(
    width: i32,
    height: i32,
    monitor: Rect,
    occupied: &[Rect],
) -> (i32, i32) {
    let (mut x, mut y) = core::initial_position(width, height, monitor);
    let step = height + 8;
    for _ in 0..24 {
        if !occupied
            .iter()
            .any(|r| core::overlap_area(x, y, width, height, *r) > 0)
        {
            break;
        }
        let next_y = y - step;
        let (nx, ny) = core::clamp_rect(x, next_y, width, height, monitor);
        if nx == x && ny == y {
            break;
        }
        x = nx;
        y = ny;
    }
    (x, y)
}

fn dropdown_above_top(anchor_y: i32, height: i32) -> i32 {
    anchor_y - height - 2
}

fn sensor_label(sensor: &Sensor, russian: bool) -> String {
    let temp_txt = match sensor.temp {
        Some(t) => format!("  {:.0}°C", t),
        None => String::new(),
    };
    let _ = russian;
    format!("{} / {}{}", sensor.name, sensor.label, temp_txt)
}

fn load_sensor_label(key: &str, russian: bool) -> String {
    if key == "auto" {
        return tr(russian, LOAD_AVERAGE_OPTION).to_string();
    }
    if let Some(index) = key.strip_prefix("cpu") {
        if !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()) {
            return format!("{} {}", tr(russian, LOAD_CORE_WORD), index);
        }
    }
    key.to_string()
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{:.0}", value)
    } else {
        let mut s = format!("{:.6}", value);
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    }
}

fn widget_alert(wc: &WidgetConfig, value: Option<f64>) -> bool {
    if !wc.alert_enabled {
        return false;
    }
    let Some(value) = value else {
        return false;
    };
    match wc.kind {
        WidgetType::Ram => core::threshold_below(value, wc.threshold),
        WidgetType::Temperature | WidgetType::Load => {
            core::threshold_reached(value, wc.threshold)
        }
        WidgetType::Custom | WidgetType::Network => false,
    }
}

fn is_valid_hex(text: &str) -> bool {
    text.len() == 7
        && text.starts_with('#')
        && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_threshold(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    if value.is_finite() && (core::THRESHOLD_MIN..=core::THRESHOLD_MAX).contains(&value) {
        Some(value)
    } else {
        None
    }
}

fn parse_load_threshold(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    if value.is_finite()
        && (core::LOAD_THRESHOLD_MIN..=core::LOAD_THRESHOLD_MAX).contains(&value)
    {
        Some(value)
    } else {
        None
    }
}

fn parse_ram_threshold(text: &str) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok()?;
    if value.is_finite()
        && (core::RAM_THRESHOLD_MIN..=core::RAM_THRESHOLD_MAX).contains(&value)
    {
        Some(value)
    } else {
        None
    }
}

fn parse_font_size(text: &str) -> Option<i32> {
    let value = text.trim().parse::<i32>().ok()?;
    if (core::FONT_SIZE_MIN..=core::FONT_SIZE_MAX).contains(&value) {
        Some(value)
    } else {
        None
    }
}

fn image_rows_per_request(max_request_bytes: usize, width: u32) -> usize {
    const PUT_IMAGE_HEADER: usize = 24;
    let stride = width as usize * 4;
    if stride == 0 {
        return 0;
    }
    max_request_bytes.saturating_sub(PUT_IMAGE_HEADER) / stride
}

fn poll_timeout_ms(deadline: f64, now: f64) -> i32 {
    let delta = (deadline - now).max(0.0);
    let ms = (delta * 1000.0).ceil();
    if ms >= i32::MAX as f64 {
        i32::MAX
    } else {
        ms as i32
    }
}

fn should_update_readings(widgets_hidden: bool, now: f64, next_tick: f64) -> bool {
    !widgets_hidden && now >= next_tick
}

fn update_debounced_field<T: PartialEq + Copy>(
    persisted: T,
    parsed: Option<T>,
    working: &mut T,
    invalid: &mut bool,
) -> bool {
    match parsed {
        Some(value) => {
            *invalid = false;
            *working = value;
            value != persisted
        }
        None => {
            *invalid = true;
            *working = persisted;
            false
        }
    }
}

fn next_menu_hover(current: Option<usize>, delta: i32, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let base = match current {
        Some(i) => i as i32,
        None => {
            if delta >= 0 {
                -1
            } else {
                0
            }
        }
    };
    Some((base + delta).rem_euclid(count as i32) as usize)
}

fn next_commit_at(
    now: f64,
    changed_valid: bool,
    dirty: bool,
    current: Option<f64>,
) -> Option<f64> {
    if changed_valid {
        Some(now + 0.25)
    } else if !dirty {
        None
    } else if current.is_none() {
        Some(now + 0.25)
    } else {
        current
    }
}

fn parse_ipc_settings_request(buf: &[u8]) -> Option<bool> {
    let pos = buf.iter().position(|&b| b == b'\n')?;
    let line = &buf[..pos];
    let line = if line.ends_with(b"\r") {
        &line[..line.len() - 1]
    } else {
        line
    };
    Some(line == b"settings")
}

// --------------------------------------------------------------------------
// Entry point and main loop

fn acquire_instance() -> Result<(File, UnixListener, PathBuf), i32> {
    let env: HashMap<String, String> = std::env::vars().collect();
    let dir = core::lock_directory(&env);
    acquire_instance_in(&dir)
}

fn acquire_instance_in(dir: &Path) -> Result<(File, UnixListener, PathBuf), i32> {
    use std::os::unix::fs::MetadataExt;
    if let Err(err) = core::prepare_instance_dir(dir) {
        eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
        return Err(1);
    }
    let lock_path = dir.join("instance.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .map_err(|err| {
            eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
            1
        })?;
    let lock_meta = file.metadata().map_err(|err| {
        eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
        1
    })?;
    if !lock_meta.is_file() || lock_meta.uid() != unsafe { libc::geteuid() } {
        eprintln!("health-widget: {}", tr(true, LOCK_ERROR));
        return Err(1);
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|err| {
            eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
            1
        })?;
    let fd = file.as_raw_fd();
    loop {
        let lock_result = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if lock_result == 0 {
            break;
        }
        let err = std::io::Error::last_os_error();
        match err.kind() {
            std::io::ErrorKind::Interrupted => continue,
            std::io::ErrorKind::WouldBlock => return Err(0),
            _ => {
                eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
                return Err(1);
            }
        }
    }
    let socket_path = dir.join("instance.sock");
    if let Err(err) = core::remove_stale_socket(&socket_path) {
        eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
        return Err(1);
    }
    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|err| {
            eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
            1
        })?;
    let listener = UnixListener::bind(&socket_path).map_err(|err| {
        eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
        1
    })?;
    let chmod_result = unsafe {
        libc::fchmodat(
            dir_file.as_raw_fd(),
            c"instance.sock".as_ptr(),
            0o600,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if chmod_result != 0 {
        let err = std::io::Error::last_os_error();
        eprintln!("health-widget: {}: {}", tr(true, LOCK_ERROR), err);
        return Err(1);
    }
    listener.set_nonblocking(true).ok();
    Ok((file, listener, socket_path))
}

fn notify_existing(socket_path: &Path) -> bool {
    let timeout = Some(Duration::from_millis(1000));
    match UnixStream::connect(socket_path) {
        Ok(mut stream) => {
            let _ = stream.set_write_timeout(timeout);
            let _ = stream.set_read_timeout(timeout);
            if stream.write_all(b"settings\n").is_err() || stream.flush().is_err() {
                return false;
            }
            let _ = stream.shutdown(Shutdown::Write);
            let mut ack = [0u8; 3];
            if stream.read_exact(&mut ack).is_err() {
                return false;
            }
            &ack == b"ok\n"
        }
        Err(_) => false,
    }
}

fn create_app(
    paths: AppPaths,
    lock_file: File,
    listener: UnixListener,
    socket_path: PathBuf,
    russian: bool,
    env: HashMap<String, String>,
) -> Result<App, String> {
    if env.get("DISPLAY").map(|s| s.is_empty()).unwrap_or(true) {
        return Err(tr(russian, REQUIRES_X11).to_string());
    }
    let (conn, screen_num) = x11rb::connect(None).map_err(|_| tr(russian, NO_DISPLAY).to_string())?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let root_visual = screen.root_visual;
    let root_depth = screen.root_depth;
    let root_colormap = screen.default_colormap;
    let screen_w = screen.width_in_pixels as i32;
    let screen_h = screen.height_in_pixels as i32;

    let mut argb_visual = None;
    let mut argb_colormap = None;
    'outer: for depth_info in &screen.allowed_depths {
        if depth_info.depth == 32 {
            for visual in &depth_info.visuals {
                if visual.class == x11rb::protocol::xproto::VisualClass::TRUE_COLOR
                    && visual.bits_per_rgb_value == 8
                {
                    argb_visual = Some(visual.visual_id);
                    let cmap = conn.generate_id().map_err(|e| e.to_string())?;
                    if conn
                        .create_colormap(
                            x11rb::protocol::xproto::ColormapAlloc::NONE,
                            cmap,
                            root,
                            visual.visual_id,
                        )
                        .is_ok()
                    {
                        argb_colormap = Some(cmap);
                    } else {
                        argb_visual = None;
                    }
                    break 'outer;
                }
            }
        }
    }

    let atoms = Atoms {
        wm_protocols: intern_atom(&conn, "WM_PROTOCOLS"),
        wm_delete: intern_atom(&conn, "WM_DELETE_WINDOW"),
        net_wm_name: intern_atom(&conn, "_NET_WM_NAME"),
        utf8_string: intern_atom(&conn, "UTF8_STRING"),
        net_wm_pid: intern_atom(&conn, "_NET_WM_PID"),
        net_wm_window_type: intern_atom(&conn, "_NET_WM_WINDOW_TYPE"),
        net_wm_window_type_dock: intern_atom(&conn, "_NET_WM_WINDOW_TYPE_DOCK"),
        net_wm_state: intern_atom(&conn, "_NET_WM_STATE"),
        net_wm_state_above: intern_atom(&conn, "_NET_WM_STATE_ABOVE"),
        net_wm_state_skip_taskbar: intern_atom(&conn, "_NET_WM_STATE_SKIP_TASKBAR"),
        net_wm_state_skip_pager: intern_atom(&conn, "_NET_WM_STATE_SKIP_PAGER"),
        wm_transient_for: intern_atom(&conn, "WM_TRANSIENT_FOR"),
        motif_hints: intern_atom(&conn, "_MOTIF_WM_HINTS"),
        wm_class: intern_atom(&conn, "WM_CLASS"),
        wm_name: AtomEnum::WM_NAME.into(),
        wm_normal_hints: intern_atom(&conn, "WM_NORMAL_HINTS"),
        wm_size_hints: intern_atom(&conn, "WM_SIZE_HINTS"),
        net_wm_allowed_actions: intern_atom(&conn, "_NET_WM_ALLOWED_ACTIONS"),
        net_wm_action_move: intern_atom(&conn, "_NET_WM_ACTION_MOVE"),
        net_wm_action_minimize: intern_atom(&conn, "_NET_WM_ACTION_MINIMIZE"),
        net_wm_action_close: intern_atom(&conn, "_NET_WM_ACTION_CLOSE"),
        net_workarea: intern_atom(&conn, "_NET_WORKAREA"),
        net_active_window: intern_atom(&conn, "_NET_ACTIVE_WINDOW"),
    };

    let composited = intern_atom(&conn, &format!("_NET_WM_CM_S{}", screen_num));
    let composited = conn
        .get_selection_owner(composited)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.owner != x11rb::NONE)
        .unwrap_or(false);
    let use_argb = composited && argb_visual.is_some();

    let fonts = Fonts::load().ok_or_else(|| tr(russian, FONTS_ERROR).to_string())?;

    let keysym_min = conn.setup().min_keycode;
    let max_keycode = conn.setup().max_keycode;
    let keymap_reply = conn
        .get_keyboard_mapping(
            keysym_min,
            max_keycode.saturating_sub(keysym_min) + 1,
        )
        .ok()
        .and_then(|c| c.reply().ok());
    let (keysym_per, keysyms) = if let Some(map) = keymap_reply {
        (map.keysyms_per_keycode as usize, map.keysyms)
    } else {
        (0, Vec::new())
    };

    let cfg = paths.load_config();
    let russian = match cfg.language.as_deref() {
        Some(core::LANGUAGE_RU) => true,
        Some(core::LANGUAGE_EN) => false,
        _ => russian,
    };

    let mut app = App {
        conn,
        root,
        root_visual,
        root_depth,
        root_colormap,
        argb_visual,
        argb_colormap,
        use_argb,
        screen_w,
        screen_h,
        atoms,
        fonts,
        paths,
        cfg,
        sensor_reader: SensorReader::default(),
        load_reader: LoadReader::new(),
        network_reader: NetworkReader::new(),
        russian,
        widgets: Vec::new(),
        drag_origins: Vec::new(),
        settings: None,
        dropdown: None,
        color_dialog: None,
        listener,
        pending_ipc: Vec::new(),
        socket_path,
        _lock_file: lock_file,
        start: Instant::now(),
        next_tick: 0.0,
        pending_commit_at: None,
        keysym_min,
        keysym_per,
        keysyms,
        dialog_title: String::new(),
        widgets_hidden: false,
        quitting: false,
    };
    app.apply_config_to_widgets(0.0);
    // Refresh an existing autostart file if the binary moved.
    let _ = core::refresh_autostart(&app.paths.autostart_path, &app.paths.executable_path);
    Ok(app)
}

fn keysym_for(app: &App, keycode: u8, shift: bool, num_lock: bool) -> Option<u32> {
    if app.keysyms.is_empty() || app.keysym_per == 0 {
        return None;
    }
    let first = app.keysym_min as usize;
    let kc = keycode as usize;
    if kc < first {
        return None;
    }
    let index = kc - first;
    let base = index * app.keysym_per;
    if base >= app.keysyms.len() {
        return None;
    }
    let col0 = app.keysyms.get(base).copied().unwrap_or(0);
    let col1 = if app.keysym_per > 1 {
        app.keysyms.get(base + 1).copied().unwrap_or(0)
    } else {
        0
    };
    resolve_keysym(col0, col1, shift, num_lock)
}

fn is_keypad_keysym(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

fn resolve_keysym(col0: u32, col1: u32, shift: bool, num_lock: bool) -> Option<u32> {
    // Keypad keys use the X11 KEYPAD type: NumLock selects the number level,
    // and Shift reverses the NumLock state.
    let shifted = if is_keypad_keysym(col0) || is_keypad_keysym(col1) {
        shift ^ num_lock
    } else {
        shift
    };
    let sym = if shifted && col1 != 0 { col1 } else { col0 };
    if sym != 0 {
        Some(sym)
    } else if col0 != 0 {
        Some(col0)
    } else {
        None
    }
}

fn keysym_char(sym: u32) -> Option<char> {
    if (0x20..=0x7e).contains(&sym) {
        char::from_u32(sym)
    } else if sym >= 0x0100_0000 {
        char::from_u32(sym - 0x0100_0000)
    } else if (0xa0..=0xff).contains(&sym) {
        char::from_u32(sym)
    } else {
        match sym {
            // Keypad digits and decimal separators.
            0xffb0..=0xffb9 => char::from_u32('0' as u32 + (sym - 0xffb0)),
            0xffae => Some('.'),
            0xffac => Some(','),
            0xffad => Some('-'),
            // Common Cyrillic keysyms (X11 0x06c0..0x06ff range mapping is close to Unicode).
            0x06a3..=0x06ff => char::from_u32(0x0400 + (sym - 0x06c0)),
            _ => None,
        }
    }
}

impl App {
    fn handle_key(&mut self, win: u32, event: &KeyPressEvent) {
        let state_bits: u16 = event.state.into();
        let shift = (state_bits & SHIFT_MASK) != 0;
        let control = (state_bits & CONTROL_MASK) != 0;
        let num_lock = (state_bits & NUM_LOCK_MASK) != 0;
        let sym = keysym_for(self, event.detail, shift, num_lock).unwrap_or(0);
        let now = self.start.elapsed().as_secs_f64();

        if let Some(idx) = self.widgets.iter().position(|w| w.win == win) {
            if sym == KEY_ESCAPE && self.widgets[idx].dragging {
                self.cancel_drag();
                return;
            }
            if sym == KEY_MENU {
                self.open_settings(now);
            }
            return;
        }

        if self.dropdown.as_ref().is_some_and(|d| d.win == win) {
            let count = self.dropdown.as_ref().map(|d| d.options.len()).unwrap_or(0);
            match sym {
                KEY_ESCAPE => self.close_dropdown(),
                KEY_UP => {
                    if let Some(dropdown) = self.dropdown.as_mut() {
                        dropdown.hover = next_menu_hover(dropdown.hover, -1, count);
                    }
                    self.render_dropdown();
                }
                KEY_DOWN => {
                    if let Some(dropdown) = self.dropdown.as_mut() {
                        dropdown.hover = next_menu_hover(dropdown.hover, 1, count);
                    }
                    self.render_dropdown();
                }
                KEY_RETURN | KEY_KP_ENTER => {
                    let key = self
                        .dropdown
                        .as_ref()
                        .and_then(|d| d.hover.and_then(|i| d.options.get(i).map(|o| o.0.clone())));
                    if let Some(key) = key {
                        self.choose_dropdown(&key, now);
                    } else {
                        self.close_dropdown();
                    }
                }
                _ => {}
            }
            return;
        }

        if self.color_dialog.as_ref().is_some_and(|d| d.win == win) {
            let mut changed = false;
            match sym {
                KEY_ESCAPE => {
                    self.close_color_dialog();
                }
                KEY_RETURN | KEY_KP_ENTER => {
                    self.finish_color_dialog(now);
                }
                KEY_BACKSPACE | KEY_DELETE => {
                    if let Some(dialog) = self.color_dialog.as_mut() {
                        if dialog.select_all {
                            dialog.hex.clear();
                            dialog.select_all = false;
                        } else {
                            dialog.hex.pop();
                        }
                        changed = true;
                    }
                }
                _ => {
                    if let Some(ch) = keysym_char(sym) {
                        if "#0123456789abcdefABCDEF".contains(ch) {
                            if let Some(dialog) = self.color_dialog.as_mut() {
                                if dialog.select_all {
                                    dialog.hex.clear();
                                    dialog.select_all = false;
                                }
                                if dialog.hex.len() < 7 {
                                    dialog.hex.push(ch);
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
            if changed {
                self.render_color_dialog();
            }
            return;
        }

        if self.settings.as_ref().is_some_and(|s| s.win == win) {
            let active = self.settings.as_ref().and_then(|s| s.active);
            match sym {
                KEY_TAB => {
                    let fields = self
                        .settings
                        .as_ref()
                        .map(|s| settings_fields(&s.cfg, s.selected))
                        .unwrap_or_default();
                    if let Some(s) = self.settings.as_mut() {
                        s.active = next_field(s.active, &fields);
                        s.select_all = true;
                    }
                    self.render_settings();
                }
                KEY_RETURN | KEY_KP_ENTER => {
                    if active.is_some() {
                        self.entry_done(now);
                    }
                }
                KEY_ESCAPE => {
                    if active.is_some() {
                        self.entry_done(now);
                        if let Some(s) = self.settings.as_mut() {
                            s.active = None;
                        }
                        self.render_settings();
                    }
                }
                KEY_BACKSPACE | KEY_DELETE => {
                    let Some(field) = active else { return };
                    if let Some(s) = self.settings.as_mut() {
                        let text = match field {
                            Field::Threshold => &mut s.threshold_text,
                            Field::Font => &mut s.font_text,
                            Field::Text => &mut s.text_text,
                        };
                        if s.select_all {
                            text.clear();
                            s.select_all = false;
                        } else {
                            text.pop();
                        }
                    }
                    self.on_entry_changed(field, now);
                }
                _ => {
                    if control {
                        // Ctrl+A supported for Latin "a" and Cyrillic "a" keysym.
                        if sym == 'a' as u32 || sym == 'A' as u32 || sym == 0x06c1 || sym == 0x06c3 {
                            if let Some(s) = self.settings.as_mut() {
                                s.select_all = true;
                            }
                            return;
                        }
                    }
                    let Some(field) = active else { return };
                    if let Some(ch) = keysym_char(sym) {
                        let allowed = match field {
                            Field::Threshold => ch.is_ascii_digit() || ch == '.' || ch == ',' || ch == '-',
                            Field::Font => ch.is_ascii_digit(),
                            Field::Text => true,
                        };
                        if allowed {
                            let mut pushed = false;
                            if let Some(s) = self.settings.as_mut() {
                                let text = match field {
                                    Field::Threshold => &mut s.threshold_text,
                                    Field::Font => &mut s.font_text,
                                    Field::Text => &mut s.text_text,
                                };
                                if s.select_all {
                                    text.clear();
                                    s.select_all = false;
                                }
                                match field {
                                    Field::Threshold => {
                                        if text.len() < 16 {
                                            text.push(ch);
                                            pushed = true;
                                        }
                                    }
                                    Field::Font => {
                                        if text.len() < 16 {
                                            text.push(ch);
                                            pushed = true;
                                        }
                                    }
                                    Field::Text => {
                                        if text.chars().count() < core::CUSTOM_TEXT_MAX {
                                            text.push(ch);
                                            pushed = true;
                                        }
                                    }
                                }
                            }
                            if pushed {
                                self.on_entry_changed(field, now);
                            }
                        }
                    }
                }
            }
        }
    }

    fn on_entry_changed(&mut self, field: Field, now: f64) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        let Some(index) = s.selected else {
            return;
        };
        let Some(persisted) = self.cfg.widgets.get(index).cloned() else {
            return;
        };
        let kind = persisted.kind;
        let changed_valid = match field {
            Field::Threshold => {
                let text = self
                    .settings
                    .as_ref()
                    .map(|s| s.threshold_text.clone())
                    .unwrap_or_default();
                let parsed = match kind {
                    WidgetType::Load => parse_load_threshold(&text),
                    WidgetType::Ram => parse_ram_threshold(&text),
                    WidgetType::Temperature | WidgetType::Custom | WidgetType::Network => {
                        parse_threshold(&text)
                    }
                };
                if let Some(s) = self.settings.as_mut() {
                    let mut invalid = s.threshold_invalid;
                    let changed = if let Some(wc) = s.cfg.widgets.get_mut(index) {
                        update_debounced_field(
                            persisted.threshold,
                            parsed,
                            &mut wc.threshold,
                            &mut invalid,
                        )
                    } else {
                        false
                    };
                    s.threshold_invalid = invalid;
                    changed
                } else {
                    false
                }
            }
            Field::Font => {
                let text = self
                    .settings
                    .as_ref()
                    .map(|s| s.font_text.clone())
                    .unwrap_or_default();
                let parsed = parse_font_size(&text);
                if let Some(s) = self.settings.as_mut() {
                    let mut invalid = s.font_invalid;
                    let changed = if let Some(wc) = s.cfg.widgets.get_mut(index) {
                        update_debounced_field(
                            persisted.font_size,
                            parsed,
                            &mut wc.font_size,
                            &mut invalid,
                        )
                    } else {
                        false
                    };
                    s.font_invalid = invalid;
                    changed
                } else {
                    false
                }
            }
            Field::Text => {
                let text = self
                    .settings
                    .as_ref()
                    .map(|s| s.text_text.clone())
                    .unwrap_or_default();
                let parsed = parse_custom_text(&text);
                if let Some(s) = self.settings.as_mut() {
                    let mut invalid = s.text_invalid;
                    let changed = if let Some(wc) = s.cfg.widgets.get_mut(index) {
                        match parsed {
                            Some(value) => {
                                invalid = false;
                                let changed = wc.text != value;
                                wc.text = value;
                                changed
                            }
                            None => {
                                invalid = true;
                                wc.text = persisted.text.clone();
                                false
                            }
                        }
                    } else {
                        false
                    };
                    s.text_invalid = invalid;
                    changed
                } else {
                    false
                }
            }
        };
        let dirty = self.settings.as_ref().is_some_and(|s| {
            s.cfg.widgets.get(index).is_some_and(|w| {
                w.threshold != persisted.threshold
                    || w.font_size != persisted.font_size
                    || w.text != persisted.text
            })
        });
        self.pending_commit_at = next_commit_at(
            now,
            changed_valid,
            dirty,
            self.pending_commit_at,
        );
        let mut regions: Vec<Rect> = vec![(20, 604, SETTINGS_W as i32 - 40, 44)];
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        match field {
            Field::Threshold => {
                let y = match kind {
                    WidgetType::Ram => RAM_ALERT_CARD_Y + ALERT_THRESHOLD_OFFSET,
                    WidgetType::Temperature
                    | WidgetType::Load
                    | WidgetType::Custom
                    | WidgetType::Network => ALERT_CARD_Y + ALERT_THRESHOLD_OFFSET,
                };
                regions.push((FIELD_X - 4, y - 4, FIELD_W + 8, FIELD_H + 8));
            }
            Field::Font => {
                let y = match kind {
                    WidgetType::Temperature
                    | WidgetType::Load
                    | WidgetType::Custom
                    | WidgetType::Ram
                    | WidgetType::Network => WIDGET_FONT_Y,
                };
                regions.push((FIELD_X - 4, y - 4, FIELD_W + 8, FIELD_H + 8));
            }
            Field::Text => {
                regions.push((FIELD_X - 4, 138 - 4, FIELD_W + 8, FIELD_H + 8));
                regions.push((300, 22, SETTINGS_W as i32 - 304, 28));
                if let Some(index) = s.selected {
                    if let Some(slot) = index.checked_sub(s.list_scroll) {
                        if slot < LIST_VISIBLE_ROWS {
                            let y = LIST_Y + slot as i32 * LIST_ROW_H;
                            regions.push((LIST_X - 1, y - 1, LIST_W + 2, LIST_ROW_BODY_H + 2));
                        }
                    }
                }
            }
        }
        self.update_settings_regions(&regions);
    }

    fn handle_button_press(&mut self, win: u32, event: &ButtonPressEvent) {
        let root_x = event.root_x as i32;
        let root_y = event.root_y as i32;
        let local_x = event.event_x as i32;
        let local_y = event.event_y as i32;
        let now = self.start.elapsed().as_secs_f64();

        if let Some(idx) = self.widgets.iter().position(|w| w.win == win) {
            if event.detail == 1 {
                if !self.cfg.move_locked {
                    let (wx, wy) = {
                        let w = &self.widgets[idx];
                        (w.x, w.y)
                    };
                    let monitors = self.monitor_rects();
                    self.drag_origins = self
                        .widgets
                        .iter()
                        .map(|w| (w.x, w.y))
                        .collect();
                    {
                        let w = &mut self.widgets[idx];
                        w.dragging = true;
                        w.drag_moved = false;
                        w.drag_start = (root_x, root_y);
                        w.drag_offset = (root_x - wx, root_y - wy);
                        w.drag_target = (wx, wy);
                        w.drag_monitors = monitors;
                    }
                    let _ = self.conn.grab_pointer(
                        false,
                        win,
                        EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                        x11rb::NONE,
                        x11rb::NONE,
                        x11rb::CURRENT_TIME,
                    );
                }
                let _ = self.conn.set_input_focus(
                    x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
                    win,
                    x11rb::CURRENT_TIME,
                );
            } else if event.detail == 3 {
                self.finish_drag_before_settings();
                self.open_settings(now);
            }
            return;
        }

        if self.settings.as_ref().is_some_and(|s| s.win == win)
            && (event.detail == 4 || event.detail == 5)
        {
            if let Some(s) = self.settings.as_mut() {
                let max_scroll = s.cfg.widgets.len().saturating_sub(LIST_VISIBLE_ROWS);
                if event.detail == 4 {
                    s.list_scroll = s.list_scroll.saturating_sub(1);
                } else if s.list_scroll < max_scroll {
                    s.list_scroll += 1;
                }
            }
            self.render_settings();
            return;
        }

        if self.dropdown.as_ref().is_some_and(|d| d.win == win)
            && (event.detail == 4 || event.detail == 5)
        {
            if let Some(d) = self.dropdown.as_mut() {
                let visible = d.options.len().min(10);
                let max_scroll = d.options.len().saturating_sub(visible);
                if event.detail == 4 {
                    d.scroll = d.scroll.saturating_sub(1);
                } else if d.scroll < max_scroll {
                    d.scroll += 1;
                }
                d.hover = None;
            }
            self.render_dropdown();
            return;
        }

        if event.detail != 1 {
            return;
        }

        if self.dropdown.as_ref().is_some_and(|d| d.win == win) {
            let (width, height, visible, scroll) = self
                .dropdown
                .as_ref()
                .map(|d| {
                    let visible = d.options.len().min(10);
                    (
                        d.width as i32,
                        d.height as i32,
                        visible,
                        d.scroll.min(d.options.len().saturating_sub(visible)),
                    )
                })
                .unwrap_or((0, 0, 0, 0));
            if local_x >= 0 && local_x < width && local_y >= 4 && local_y < height {
                let row = ((local_y - 4) / 30) as usize;
                let key = if row < visible {
                    self.dropdown
                        .as_ref()
                        .and_then(|d| d.options.get(scroll + row).map(|o| o.0.clone()))
                } else {
                    None
                };
                if let Some(key) = key {
                    self.choose_dropdown(&key, now);
                } else {
                    self.close_dropdown();
                }
            } else {
                self.close_dropdown();
            }
            return;
        }

        if self.color_dialog.as_ref().is_some_and(|d| d.win == win) {
            let action = self.color_dialog.as_ref().and_then(|dialog| {
                dialog
                    .hits
                    .iter()
                    .find(|h| {
                        local_x >= h.rect.0
                            && local_x < h.rect.0 + h.rect.2
                            && local_y >= h.rect.1
                            && local_y < h.rect.1 + h.rect.3
                    })
                    .map(|h| h.action.clone())
            });
            match action {
                Some(DialogHitAction::Swatch(hex)) => {
                    if let Some(dialog) = self.color_dialog.as_mut() {
                        dialog.hex = hex;
                        dialog.select_all = false;
                    }
                    self.render_color_dialog();
                }
                Some(DialogHitAction::Ok) => self.finish_color_dialog(now),
                Some(DialogHitAction::Cancel) => self.close_color_dialog(),
                None => {}
            }
            return;
        }

        if self.settings.as_ref().is_some_and(|s| s.win == win) {
            if self.color_dialog.is_some() || self.dropdown.is_some() {
                return;
            }
            let hit = self.settings.as_ref().and_then(|s| {
                s.hits
                    .iter()
                    .find(|h| h.contains(local_x, local_y))
                    .map(|h| h.kind)
            });
            match hit {
                Some(HitKind::SelectWidget(index)) => {
                    self.select_settings_widget(index, now);
                    let scroll = self.settings.as_ref().map(|s| s.list_scroll).unwrap_or(0);
                    self.begin_list_drag(win, index, scroll);
                }
                Some(HitKind::DeleteWidget(index)) => self.delete_widget(index, now),
                Some(HitKind::AddWidget) => self.open_add_dropdown(),
                Some(HitKind::Sensor) => self.open_dropdown(HitKind::Sensor),
                Some(HitKind::Unit) => self.open_dropdown(HitKind::Unit),
                Some(HitKind::NetworkInterface) => {
                    self.open_dropdown(HitKind::NetworkInterface)
                }
                Some(HitKind::NetworkUnit) => self.open_dropdown(HitKind::NetworkUnit),
                Some(HitKind::ArrowStyle) => self.open_dropdown(HitKind::ArrowStyle),
                Some(HitKind::ArrowsEnabled) => self.toggle_network_arrows(now),
                Some(HitKind::ShowUnits) => self.toggle_show_units(now),
                Some(HitKind::Threshold) => {
                    if let Some(s) = self.settings.as_mut() {
                        s.select_all = s.active != Some(Field::Threshold);
                        s.active = Some(Field::Threshold);
                    }
                    self.render_settings();
                }
                Some(HitKind::Font) => {
                    if let Some(s) = self.settings.as_mut() {
                        s.select_all = s.active != Some(Field::Font);
                        s.active = Some(Field::Font);
                    }
                    self.render_settings();
                }
                Some(HitKind::Text) => {
                    if let Some(s) = self.settings.as_mut() {
                        s.select_all = s.active != Some(Field::Text);
                        s.active = Some(Field::Text);
                    }
                    self.render_settings();
                }
                Some(HitKind::NormalColor) => self.open_color_dialog(ColorTarget::Normal),
                Some(HitKind::AlertColor) => self.open_color_dialog(ColorTarget::Alert),
                Some(HitKind::AlertEnabled) => self.toggle_alert_enabled(now),
                Some(HitKind::Autostart) => self.toggle_autostart(),
                Some(HitKind::Language) => self.toggle_language(),
                Some(HitKind::Grouped) => {
                    self.toggle_global_flag(0);
                    self.render_settings();
                }
                Some(HitKind::MoveLocked) => {
                    self.toggle_global_flag(1);
                    self.render_settings();
                }
                Some(HitKind::Hide) => self.toggle_widgets_visibility(),
                None => {
                    let had_active = self.settings.as_ref().is_some_and(|s| s.active.is_some());
                    if had_active {
                        self.entry_done(now);
                        if let Some(s) = self.settings.as_mut() {
                            s.active = None;
                        }
                        self.render_settings();
                    }
                }
            }
        }
    }

    fn handle_button_release(&mut self, win: u32, event: &ButtonReleaseEvent) {
        if event.detail != 1 {
            return;
        }
        if self.settings.as_ref().is_some_and(|s| s.win == win) {
            if let Some(drag) = self.settings.as_mut().and_then(|s| s.list_drag.take()) {
                let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                let now = self.start.elapsed().as_secs_f64();
                if drag.target != drag.index {
                    self.reorder_settings_widget(drag.index, drag.target, now);
                } else {
                    self.render_settings();
                }
            }
            return;
        }
        if let Some(idx) = self.widgets.iter().position(|w| w.win == win) {
            if self.widgets[idx].dragging {
                let now = self.start.elapsed().as_secs_f64();
                self.finish_drag(idx, now);
            }
        }
    }

    fn handle_motion(&mut self, win: u32, event: &MotionNotifyEvent) {
        let root_x = event.root_x as i32;
        let root_y = event.root_y as i32;
        let local_x = event.event_x as i32;
        let local_y = event.event_y as i32;
        if let Some(idx) = self.widgets.iter().position(|w| w.win == win) {
            if self.widgets[idx].dragging {
                let origin = self.drag_origins.get(idx).copied();
                self.drag_widget(idx, root_x, root_y);
                if let (Some((ox, oy)), Some(widget)) =
                    (origin, self.widgets.get_mut(idx))
                {
                    if widget.x != ox || widget.y != oy {
                        widget.drag_moved = true;
                    }
                }
            }
            return;
        }
        if self.dropdown.as_ref().is_some_and(|d| d.win == win) {
            let (visible, width, height) = self
                .dropdown
                .as_ref()
                .map(|d| {
                    (
                        d.options.len().min(10),
                        d.width as i32,
                        d.height as i32,
                    )
                })
                .unwrap_or((0, 0, 0));
            let inside =
                local_x >= 0 && local_x < width && local_y >= 4 && local_y < height;
            let hover = if inside {
                let row = ((local_y - 4) / 30) as usize;
                if row < visible { Some(row) } else { None }
            } else {
                None
            };
            let changed = self
                .dropdown
                .as_ref()
                .map(|d| d.hover != hover)
                .unwrap_or(false);
            if changed {
                if let Some(dropdown) = self.dropdown.as_mut() {
                    dropdown.hover = hover;
                }
                self.render_dropdown();
            }
            return;
        }
        if self.settings.as_ref().is_some_and(|s| s.win == win) {
            if let Some(drag) = self.settings.as_ref().and_then(|s| s.list_drag) {
                let count = self
                    .settings
                    .as_ref()
                    .map(|s| s.cfg.widgets.len())
                    .unwrap_or(0);
                if let Some(target) = list_drag_target(local_y, drag.scroll, count) {
                    if target != drag.target {
                        if let Some(s) = self.settings.as_mut() {
                            if let Some(d) = s.list_drag.as_mut() {
                                d.target = target;
                            }
                            s.hover = None;
                        }
                        self.render_settings();
                    }
                }
                return;
            }
            let hover = self.settings.as_ref().and_then(|s| {
                s.hits
                    .iter()
                    .find(|h| h.contains(local_x, local_y))
                    .map(|h| h.kind)
            });
            let changed = self
                .settings
                .as_ref()
                .map(|s| s.hover != hover)
                .unwrap_or(false);
            if changed {
                if let Some(s) = self.settings.as_mut() {
                    s.hover = hover;
                }
                self.render_settings();
            }
        }
    }

    fn handle_expose(&mut self, win: u32) {
        if let Some(idx) = self.widgets.iter().position(|w| w.win == win) {
            self.redraw_widget(idx);
        } else if self.settings.as_ref().is_some_and(|s| s.win == win) {
            self.render_settings();
        } else if self.dropdown.as_ref().is_some_and(|d| d.win == win) {
            self.render_dropdown();
        } else if self.color_dialog.as_ref().is_some_and(|d| d.win == win) {
            self.render_color_dialog();
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Expose(e) => self.handle_expose(e.window),
            Event::ButtonPress(e) => self.handle_button_press(e.event, &e),
            Event::ButtonRelease(e) => self.handle_button_release(e.event, &e),
            Event::MotionNotify(e) => self.handle_motion(e.event, &e),
            Event::KeyPress(e) => self.handle_key(e.event, &e),
            Event::FocusIn(e) => {
                if let Some(idx) = self.widgets.iter().position(|w| w.win == e.event) {
                    self.widgets[idx].focused = true;
                    self.redraw_widget(idx);
                }
            }
            Event::FocusOut(e) => {
                if let Some(idx) = self.widgets.iter().position(|w| w.win == e.event) {
                    self.widgets[idx].focused = false;
                    self.redraw_widget(idx);
                } else if self.settings.as_ref().is_some_and(|s| s.win == e.event) {
                    let active = self.settings.as_ref().is_some_and(|s| s.active.is_some());
                    if active {
                        let now = self.start.elapsed().as_secs_f64();
                        self.entry_done(now);
                        if let Some(s) = self.settings.as_mut() {
                            s.active = None;
                            s.select_all = false;
                        }
                        self.render_settings();
                    }
                }
            }
            Event::ConfigureNotify(e) => self.handle_configure(&e),
            Event::ClientMessage(e) => self.handle_client_message(&e),
            Event::DestroyNotify(e) => {
                if self.widgets.iter().any(|w| w.win == e.window) {
                    self.request_quit();
                }
            }
            _ => {}
        }
    }

    fn handle_configure(&mut self, event: &ConfigureNotifyEvent) {
        if self.settings.as_ref().is_some_and(|s| s.win == event.window) {
            let (x, y) = self.window_root_pos(event.window);
            if let Some(s) = self.settings.as_mut() {
                s.x = x;
                s.y = y;
            }
        }
    }

    fn handle_client_message(&mut self, event: &ClientMessageEvent) {
        if event.type_ == self.atoms.wm_protocols
            && event.format == 32
            && event.data.as_data32()[0] == self.atoms.wm_delete
        {
            let now = self.start.elapsed().as_secs_f64();
            if self.settings.as_ref().is_some_and(|s| s.win == event.window) {
                self.close_settings(now);
            } else if self.color_dialog.as_ref().is_some_and(|d| d.win == event.window) {
                self.close_color_dialog();
            } else if self.widgets.iter().any(|w| w.win == event.window) {
                self.request_quit();
            }
        }
    }

    fn toggle_widgets_visibility(&mut self) {
        if self.widgets_hidden {
            self.widgets_hidden = false;
            let now = self.start.elapsed().as_secs_f64();
            self.apply_config_to_widgets(now);
            self.next_tick = now + 1.0;
        } else {
            self.cancel_drag();
            self.widgets_hidden = true;
            self.next_tick = f64::INFINITY;
            self.load_reader = LoadReader::new();
            self.network_reader = NetworkReader::new();
            for w in &self.widgets {
                let _ = self.conn.unmap_window(w.win);
            }
        }
        let _ = self.conn.flush();
        self.render_settings();
    }

    fn request_quit(&mut self) {
        if self.quitting {
            return;
        }
        let now = self.start.elapsed().as_secs_f64();
        self.cancel_drag();
        self.close_settings(now);
        self.close_dropdown_noredraw();
        let _ = self.conn.flush();
        self.quitting = true;
    }

    fn cleanup(&mut self) {
        self.persist_pending_settings();
        self.pending_ipc.clear();
        self.close_color_dialog();
        self.close_dropdown_noredraw();
        if let Some(s) = self.settings.take() {
            self.destroy_window(s.win, s.gc);
        }
        let widgets = std::mem::take(&mut self.widgets);
        for w in widgets {
            self.destroy_window(w.win, w.gc);
        }
        let _ = self.conn.flush();
        let _ = fs::remove_file(&self.socket_path);
    }

    fn process_listener(&mut self, now: f64) {
        const IPC_DEADLINE: f64 = 0.4;
        loop {
            match self.listener.accept() {
                Ok((stream, _addr)) => {
                    if stream.set_nonblocking(true).is_ok() {
                        self.pending_ipc.push(PendingIpc {
                            stream,
                            buf: [0u8; 64],
                            len: 0,
                            deadline: now + IPC_DEADLINE,
                        });
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        self.pump_ipc(now);
    }

    fn pump_ipc(&mut self, now: f64) {
        let mut i = 0;
        while i < self.pending_ipc.len() {
            let mut ready = None;
            let mut drop_conn = false;
            {
                let pending = &mut self.pending_ipc[i];
                if let Some(is_settings) =
                    parse_ipc_settings_request(&pending.buf[..pending.len])
                {
                    ready = Some(is_settings);
                } else if now >= pending.deadline || pending.len == pending.buf.len() {
                    drop_conn = true;
                } else {
                    loop {
                        match pending.stream.read(&mut pending.buf[pending.len..]) {
                            Ok(0) => {
                                drop_conn = true;
                                break;
                            }
                            Ok(n) => {
                                pending.len += n;
                                if let Some(is_settings) =
                                    parse_ipc_settings_request(&pending.buf[..pending.len])
                                {
                                    ready = Some(is_settings);
                                    break;
                                }
                                if pending.len == pending.buf.len() {
                                    drop_conn = true;
                                    break;
                                }
                            }
                            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(_) => {
                                drop_conn = true;
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(is_settings) = ready {
                let mut pending = self.pending_ipc.remove(i);
                if is_settings {
                    self.open_settings(now);
                    let _ = pending.stream.write_all(b"ok\n");
                    let _ = pending.stream.flush();
                }
                continue;
            }
            if drop_conn {
                self.pending_ipc.remove(i);
                continue;
            }
            i += 1;
        }
    }

    fn next_timeout_ms(&self, now: f64) -> i32 {
        let mut next = self.next_tick;
        if let Some(t) = self.pending_commit_at {
            next = next.min(t);
        }
        for pending in &self.pending_ipc {
            next = next.min(pending.deadline);
        }
        poll_timeout_ms(next, now)
    }

    fn tick(&mut self, now: f64) {
        if should_update_readings(self.widgets_hidden, now, self.next_tick) {
            self.update_readings(now);
            self.next_tick = now + 1.0;
        }
        if self
            .pending_commit_at
            .is_some_and(|t| now >= t)
        {
            let before = self.settings.as_ref().and_then(|s| s.save_error.clone());
            self.flush_settings_commit(now);
            let after = self.settings.as_ref().and_then(|s| s.save_error.clone());
            if before != after {
                self.render_settings();
            }
        }
    }

    fn run(&mut self) {
        self.next_tick = self.start.elapsed().as_secs_f64() + 1.0;
        loop {
            if self.quitting {
                break;
            }
            let now = self.start.elapsed().as_secs_f64();
            self.tick(now);
            if self.conn.flush().is_err() {
                break;
            }
            let timeout = self.next_timeout_ms(now);
            let xfd = self.conn.stream().as_raw_fd();
            let sfd = self.listener.as_raw_fd();
            let mut fds = Vec::with_capacity(2 + self.pending_ipc.len());
            fds.push(libc::pollfd {
                fd: xfd,
                events: libc::POLLIN,
                revents: 0,
            });
            fds.push(libc::pollfd {
                fd: sfd,
                events: libc::POLLIN,
                revents: 0,
            });
            for pending in &self.pending_ipc {
                fds.push(libc::pollfd {
                    fd: pending.stream.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
            }
            let result = unsafe {
                libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout)
            };
            if result < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            let mut connection_lost = false;
            if (fds[0].revents & libc::POLLIN) != 0 {
                loop {
                    match self.conn.poll_for_event() {
                        Ok(Some(event)) => self.handle_event(event),
                        Ok(None) => break,
                        Err(_) => {
                            connection_lost = true;
                            break;
                        }
                    }
                    if self.quitting {
                        break;
                    }
                }
            }
            if connection_lost
                || (fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
            {
                break;
            }
            if (fds[1].revents & libc::POLLIN) != 0 {
                let now = self.start.elapsed().as_secs_f64();
                self.process_listener(now);
            }
            let now = self.start.elapsed().as_secs_f64();
            self.pump_ipc(now);
            if self.quitting {
                break;
            }
        }
        self.cleanup();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("health-widget {}", core::APP_VERSION);
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Usage: health-widget [--settings] [--version]");
        return;
    }
    let open_settings_flag = args.iter().any(|a| a == "--settings");
    let env: HashMap<String, String> = std::env::vars().collect();
    let russian = core::locale_is_russian(&env);
    let paths = AppPaths::from_process();

    let (lock_file, listener, socket_path) = match acquire_instance() {
        Ok(value) => value,
        Err(code) => {
            if code == 0 {
                if open_settings_flag && notify_existing(&lock_directory_socket()) {
                    std::process::exit(0);
                }
                eprintln!("health-widget: {}", tr(russian, ALREADY_RUNNING));
                std::process::exit(1);
            }
            std::process::exit(code);
        }
    };

    let mut app = match create_app(
        paths,
        lock_file,
        listener,
        socket_path,
        russian,
        env,
    ) {
        Ok(app) => app,
        Err(message) => {
            eprintln!("health-widget: {}", message);
            std::process::exit(1);
        }
    };
    if open_settings_flag {
        let now = app.start.elapsed().as_secs_f64();
        app.open_settings(now);
    }
    app.run();
}

fn lock_directory_socket() -> PathBuf {
    let env: HashMap<String, String> = std::env::vars().collect();
    core::lock_directory(&env).join("instance.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parsers_validate_ranges() {
        assert_eq!(parse_threshold("75"), Some(75.0));
        assert_eq!(parse_threshold(" 65,5 "), Some(65.5));
        assert_eq!(parse_threshold("29.9"), None);
        assert_eq!(parse_threshold("116"), None);
        assert_eq!(parse_threshold("bad"), None);
        assert_eq!(parse_threshold("NaN"), None);
        assert_eq!(parse_font_size("12"), Some(12));
        assert_eq!(parse_font_size("8"), Some(8));
        assert_eq!(parse_font_size("24"), Some(24));
        assert_eq!(parse_font_size("7"), None);
        assert_eq!(parse_font_size("25"), None);
        assert_eq!(parse_font_size("12.5"), None);
        assert!(is_valid_hex("#aBc123"));
        assert!(!is_valid_hex("aBc123"));
        assert!(!is_valid_hex("#abc"));
        assert_eq!(format_number(80.0), "80");
        assert_eq!(format_number(65.5), "65.5");
    }

    #[test]
    fn load_threshold_parser_validates_range() {
        assert_eq!(parse_load_threshold("0"), Some(0.0));
        assert_eq!(parse_load_threshold("100"), Some(100.0));
        assert_eq!(parse_load_threshold(" 42,5 "), Some(42.5));
        assert_eq!(parse_load_threshold("-0.1"), None);
        assert_eq!(parse_load_threshold("100.1"), None);
        assert_eq!(parse_load_threshold("abc"), None);
        assert_eq!(parse_load_threshold("NaN"), None);
    }

    #[test]
    fn ram_threshold_parser_validates_range() {
        assert_eq!(parse_ram_threshold("0"), Some(0.0));
        assert_eq!(parse_ram_threshold("1000"), Some(1000.0));
        assert_eq!(parse_ram_threshold(" 512,5 "), Some(512.5));
        assert_eq!(parse_ram_threshold("1048576"), Some(1048576.0));
        assert_eq!(parse_ram_threshold("-0.1"), None);
        assert_eq!(parse_ram_threshold("1048576.1"), None);
        assert_eq!(parse_ram_threshold("abc"), None);
        assert_eq!(parse_ram_threshold("NaN"), None);
    }

    #[test]
    fn keypad_keysym_resolution_and_chars() {
        // keypad key: [KP_End, KP_1]
        assert_eq!(resolve_keysym(0xff9c, 0xffb1, false, false), Some(0xff9c));
        assert_eq!(resolve_keysym(0xff9c, 0xffb1, false, true), Some(0xffb1));
        assert_eq!(resolve_keysym(0xff9c, 0xffb1, true, false), Some(0xffb1));
        assert_eq!(resolve_keysym(0xff9c, 0xffb1, true, true), Some(0xff9c));
        // regular key: [1, exclam]
        assert_eq!(
            resolve_keysym('1' as u32, '!' as u32, false, true),
            Some('1' as u32)
        );
        assert_eq!(
            resolve_keysym('1' as u32, '!' as u32, true, true),
            Some('!' as u32)
        );
        assert_eq!(keysym_char(0xffb0), Some('0'));
        assert_eq!(keysym_char(0xffb9), Some('9'));
        assert_eq!(keysym_char(0xffae), Some('.'));
        assert_eq!(keysym_char(0xffac), Some(','));
        assert_eq!(keysym_char(0xffad), Some('-'));
    }

    #[test]
    fn menu_hover_cycle() {
        assert_eq!(next_menu_hover(None, 1, 4), Some(0));
        assert_eq!(next_menu_hover(None, -1, 4), Some(3));
        assert_eq!(next_menu_hover(Some(3), 1, 4), Some(0));
        assert_eq!(next_menu_hover(Some(0), -1, 4), Some(3));
        assert_eq!(next_menu_hover(Some(1), 1, 4), Some(2));
    }

    #[test]
    fn dropdown_above_button_has_gap() {
        assert_eq!(dropdown_above_top(472, 68), 402);
        assert!(dropdown_above_top(472, 68) + 68 < 472);
        assert_eq!(dropdown_above_top(472, 38), 432);
    }

    #[test]
    fn initial_position_avoids_occupied_widget() {
        let monitor = (0, 0, 800, 600);
        let base = core::initial_position(80, 20, monitor);
        let occupied = [(base.0, base.1, 80, 20)];
        let (x, y) = initial_position_avoiding(80, 20, monitor, &occupied);
        assert_eq!(x, base.0);
        assert!(y < base.1);
        assert_eq!(core::overlap_area(x, y, 80, 20, occupied[0]), 0);
        assert!(y >= monitor.1 && y + 20 <= monitor.1 + monitor.3);

        let empty = initial_position_avoiding(80, 20, monitor, &[]);
        assert_eq!(empty, base);
    }

    #[test]
    fn settings_texts_follow_selection() {
        let mut cfg = Config::default();
        cfg.widgets.push(WidgetConfig::load_default());
        cfg.widgets.push(WidgetConfig::custom_default());
        cfg.widgets.push(WidgetConfig::ram_default());
        let (threshold, font, text) = settings_texts(&cfg, Some(0));
        assert_eq!(threshold, "80");
        assert_eq!(font, "12");
        assert_eq!(text, "");
        let (threshold, font, text) = settings_texts(&cfg, Some(1));
        assert_eq!(threshold, "100");
        assert_eq!(font, "12");
        assert_eq!(text, "");
        let (threshold, font, text) = settings_texts(&cfg, Some(2));
        assert_eq!(threshold, "");
        assert_eq!(font, "12");
        assert_eq!(text, "-");
        let (threshold, font, text) = settings_texts(&cfg, Some(3));
        assert_eq!(threshold, "1000");
        assert_eq!(font, "12");
        assert_eq!(text, "");
        assert_eq!(
            settings_texts(&cfg, None),
            (String::new(), String::new(), String::new())
        );
    }

    #[test]
    fn load_sensor_labels_cover_average_and_cores() {
        assert_eq!(load_sensor_label("auto", true), "Среднее (все ядра)");
        assert_eq!(load_sensor_label("auto", false), "Average (all cores)");
        assert_eq!(load_sensor_label("cpu0", true), "Ядро 0");
        assert_eq!(load_sensor_label("cpu12", false), "Core 12");
        assert_eq!(load_sensor_label("custom", true), "custom");
    }

    #[test]
    fn custom_text_validation_and_labels() {
        assert_eq!(parse_custom_text("-"), Some("-".to_string()));
        assert_eq!(parse_custom_text("CPU"), Some("CPU".to_string()));
        let max = "a".repeat(core::CUSTOM_TEXT_MAX);
        assert_eq!(parse_custom_text(&max), Some(max));
        assert_eq!(parse_custom_text(""), None);
        assert_eq!(parse_custom_text(&"a".repeat(core::CUSTOM_TEXT_MAX + 1)), None);
        let wc = WidgetConfig::custom_default();
        assert_eq!(widget_list_label(&wc, false), "Custom text: -");
        assert_eq!(widget_list_label(&wc, true), "Свой текст: -");
        let ram = WidgetConfig::ram_default();
        assert_eq!(widget_list_label(&ram, false), "Free RAM");
        assert_eq!(widget_list_label(&ram, true), "Остаток ОЗУ");
        assert_eq!(ram_unit_label(core::RamUnit::Mb, true), "Mb");
        assert_eq!(ram_unit_label(core::RamUnit::Gb, true), "Gb");
        assert_eq!(ram_unit_label(core::RamUnit::Mb, false), "Mb");
        assert_eq!(ram_unit_label(core::RamUnit::Gb, false), "Gb");
        assert_eq!(RAM_UNIT_LABEL.ru, "Единицы измерения");
        assert_eq!(RAM_UNIT_LABEL.en, "Units of measurement");
        assert_eq!(RAM_SHOW_UNIT_LABEL.ru, "Показывать единицы измерения");
        assert_eq!(RAM_SHOW_UNIT_LABEL.en, "Show units of measurement");
        assert_eq!(ALERT_OFF_STATUS.ru, "выключена");
        assert_eq!(ALERT_OFF_STATUS.en, "off");
        assert_eq!(ALERT_OFF_HINT.ru, "Порог и цвет не применяются.");
        assert_eq!(
            ALERT_OFF_HINT.en,
            "Threshold and color are not applied."
        );
    }

    #[test]
    fn settings_field_cycle_depends_on_widget_type() {
        let mut cfg = Config::default();
        cfg.widgets.push(WidgetConfig::custom_default());
        cfg.widgets.push(WidgetConfig::ram_default());
        let temp_fields = settings_fields(&cfg, Some(0));
        assert_eq!(temp_fields, vec![Field::Threshold, Field::Font]);
        assert_eq!(next_field(None, &temp_fields), Some(Field::Threshold));
        assert_eq!(
            next_field(Some(Field::Threshold), &temp_fields),
            Some(Field::Font)
        );
        assert_eq!(
            next_field(Some(Field::Font), &temp_fields),
            Some(Field::Threshold)
        );
        cfg.widgets[0].alert_enabled = false;
        assert_eq!(settings_fields(&cfg, Some(0)), vec![Field::Font]);
        cfg.widgets[0].alert_enabled = true;
        let custom_fields = settings_fields(&cfg, Some(1));
        assert_eq!(custom_fields, vec![Field::Text, Field::Font]);
        assert_eq!(next_field(Some(Field::Font), &custom_fields), Some(Field::Text));
        let ram_fields = settings_fields(&cfg, Some(2));
        assert_eq!(ram_fields, vec![Field::Font]);
        cfg.widgets[2].alert_enabled = true;
        let ram_alert_fields = settings_fields(&cfg, Some(2));
        assert_eq!(ram_alert_fields, vec![Field::Threshold, Field::Font]);
        assert_eq!(
            next_field(Some(Field::Font), &ram_alert_fields),
            Some(Field::Threshold)
        );
        cfg.widgets[2].alert_enabled = false;
        assert_eq!(next_field(Some(Field::Font), &ram_fields), Some(Field::Font));
        assert_eq!(next_field(None, &[]), None);
    }

    #[test]
    fn alert_respects_enabled_flag() {
        let mut wc = WidgetConfig::load_default();
        wc.threshold = 50.0;
        assert!(widget_alert(&wc, Some(50.0)));
        assert!(widget_alert(&wc, Some(80.0)));
        assert!(!widget_alert(&wc, Some(49.0)));
        assert!(!widget_alert(&wc, None));
        wc.alert_enabled = false;
        assert!(!widget_alert(&wc, Some(100.0)));
        assert!(!widget_alert(&wc, Some(50.0)));

        let mut ram = WidgetConfig::ram_default();
        assert!(!widget_alert(&ram, Some(500.0)));
        ram.alert_enabled = true;
        ram.threshold = 1000.0;
        assert!(widget_alert(&ram, Some(999.0)));
        assert!(!widget_alert(&ram, Some(1000.0)));
        assert!(!widget_alert(&ram, Some(1500.0)));
        assert!(!widget_alert(&ram, None));
        ram.alert_enabled = false;
        assert!(!widget_alert(&ram, Some(500.0)));
    }

    #[test]
    fn network_labels_strings_and_settings() {
        let mut wc = WidgetConfig::network_default();
        wc.network_interface = "wlan0".to_string();
        assert_eq!(widget_list_label(&wc, true), "Скорость сети");
        assert_eq!(widget_list_label(&wc, false), "Network speed");
        assert_eq!(
            network_interface_kind_label(core::InterfaceKind::Wifi, true),
            "Wi-Fi"
        );
        assert_eq!(
            network_interface_kind_label(core::InterfaceKind::Wired, true),
            "Проводной"
        );
        assert_eq!(
            network_interface_kind_label(core::InterfaceKind::Other, false),
            "Network"
        );
        assert_eq!(
            ARROW_STYLES.map(|s| s.pair()),
            [
                "↓ ↑".to_string(),
                "▼ ▲".to_string(),
                "⇓ ⇑".to_string(),
                "⇩ ⇧".to_string(),
                "⬇ ⬆".to_string(),
            ]
        );
        assert_eq!(NETWORK_WIDGET_NAME.ru, "Скорость сети");
        assert_eq!(NETWORK_WIDGET_NAME.en, "Network speed");
        assert_eq!(NETWORK_INTERFACE_LABEL.ru, "Интерфейс");
        assert_eq!(NETWORK_UNIT_LABEL.ru, "Единицы измерения");
        assert_eq!(NETWORK_UNIT_LABEL.en, "Units of measurement");
        assert_eq!(network_unit_label(core::NetworkUnit::Mbit, true), "Mbit/s");
        assert_eq!(network_unit_label(core::NetworkUnit::Mbyte, true), "MB/s");
        assert_eq!(network_unit_label(core::NetworkUnit::Mbit, false), "Mbit/s");
        assert_eq!(network_unit_label(core::NetworkUnit::Mbyte, false), "MB/s");
        assert_eq!(NETWORK_SHOW_UNIT_LABEL.ru, "Показывать единицы измерения");
        assert_eq!(NETWORK_SHOW_UNIT_LABEL.en, "Show units of measurement");
        assert_eq!(NETWORK_ARROWS_LABEL.ru, "Показывать стрелки");
        assert_eq!(NETWORK_ARROWS_LABEL.en, "Show arrows");
        assert_eq!(NETWORK_ARROW_STYLE_LABEL.ru, "Вид стрелок");
        assert_eq!(NETWORK_NO_INTERFACES.en, "No available interfaces");

        let iface = core::NetworkInterface {
            name: "wlan0".to_string(),
            kind: core::InterfaceKind::Wifi,
            active: true,
        };
        assert_eq!(network_interface_option_label(&iface, true), "Wi-Fi — wlan0");
        assert_eq!(
            network_interface_display(&wc, &[iface], true),
            "Wi-Fi — wlan0"
        );
        let mut missing = wc.clone();
        missing.network_interface = "eth9".to_string();
        assert_eq!(
            network_interface_display(&missing, &[], true),
            "Сеть — eth9"
        );
        missing.network_interface.clear();
        assert_eq!(
            network_interface_display(&missing, &[], true),
            "Нет доступных интерфейсов"
        );

        let mut cfg = Config::default();
        cfg.widgets.push(WidgetConfig::network_default());
        assert_eq!(settings_fields(&cfg, Some(1)), vec![Field::Font]);
        assert_eq!(settings_texts(&cfg, Some(1)).0, "");
        assert_eq!(settings_texts(&cfg, Some(1)).1, "12");
        assert_eq!(settings_texts(&cfg, Some(1)).2, "");
    }

    #[test]
    fn widget_reorder_and_drag_target() {
        let mut widgets = vec![
            WidgetConfig::temperature_default(),
            WidgetConfig::load_default(),
            WidgetConfig::ram_default(),
        ];
        assert!(reorder_widgets(&mut widgets, 0, 2));
        assert_eq!(
            widgets.iter().map(|w| w.kind).collect::<Vec<_>>(),
            vec![WidgetType::Load, WidgetType::Ram, WidgetType::Temperature]
        );
        assert!(reorder_widgets(&mut widgets, 2, 1));
        assert_eq!(
            widgets.iter().map(|w| w.kind).collect::<Vec<_>>(),
            vec![WidgetType::Load, WidgetType::Temperature, WidgetType::Ram]
        );
        assert!(!reorder_widgets(&mut widgets, 1, 1));
        assert!(!reorder_widgets(&mut widgets, 0, 3));
        assert!(!reorder_widgets(&mut widgets, 3, 0));

        assert_eq!(list_drag_target(-100, 0, 4), Some(0));
        assert_eq!(list_drag_target(LIST_Y, 0, 4), Some(0));
        assert_eq!(
            list_drag_target(LIST_Y + 2 * LIST_ROW_H + 10, 0, 4),
            Some(2)
        );
        assert_eq!(list_drag_target(10_000, 0, 4), Some(3));
        assert_eq!(list_drag_target(10_000, 2, 5), Some(4));
        assert_eq!(list_drag_target(0, 0, 0), None);
    }

    #[test]
    fn image_chunks_fit_request_limit() {
        assert_eq!(image_rows_per_request(262_140, 440), 148);
        assert_eq!(image_rows_per_request(24, 1), 0);
        assert_eq!(image_rows_per_request(27, 1), 0);
        assert_eq!(image_rows_per_request(28, 1), 1);
        assert_eq!(image_rows_per_request(24 + 4 * 65_536, 1), 65_536);
        assert_eq!(image_rows_per_request(1_048_576, 0), 0);
    }

    #[test]
    fn debounce_helpers_revert_invalid_and_reschedule() {
        let mut working = 80.0;
        let mut invalid = false;
        assert!(update_debounced_field(
            80.0,
            Some(60.0),
            &mut working,
            &mut invalid
        ));
        assert_eq!(working, 60.0);
        assert!(!invalid);
        assert_eq!(next_commit_at(1.0, true, true, None), Some(1.25));
        assert!(!update_debounced_field(
            80.0,
            None,
            &mut working,
            &mut invalid
        ));
        assert_eq!(working, 80.0);
        assert!(invalid);
        assert_eq!(next_commit_at(2.0, false, false, Some(1.25)), None);
        assert!(update_debounced_field(
            80.0,
            Some(60.0),
            &mut working,
            &mut invalid
        ));
        assert_eq!(next_commit_at(3.0, true, true, None), Some(3.25));
        assert_eq!(next_commit_at(4.0, false, true, Some(3.25)), Some(3.25));

        let mut font = 12;
        let mut font_invalid = false;
        assert!(update_debounced_field(
            12,
            Some(20),
            &mut font,
            &mut font_invalid
        ));
        assert_eq!(font, 20);
        assert_eq!(parse_font_size("600"), None);
        assert!(!update_debounced_field(
            12,
            parse_font_size("600"),
            &mut font,
            &mut font_invalid
        ));
        assert_eq!(font, 12);
        assert!(font_invalid);
    }

    #[test]
    fn ipc_request_requires_newline() {
        assert_eq!(parse_ipc_settings_request(b"settings"), None);
        assert_eq!(parse_ipc_settings_request(b"settings\n"), Some(true));
        assert_eq!(parse_ipc_settings_request(b"settings\r\n"), Some(true));
        assert_eq!(parse_ipc_settings_request(b"quit\n"), Some(false));
    }

    #[test]
    fn acquire_instance_enforces_private_lock_and_socket() {
        use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
        let tmp = std::env::temp_dir().join(format!(
            "health-widget-instance-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let dir = tmp.join("runtime/health-widget");
        let lock_path = dir.join("instance.lock");
        let socket_path = dir.join("instance.sock");

        let (lock, listener, socket) = acquire_instance_in(&dir).unwrap();
        assert_eq!(
            fs::metadata(&lock_path).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(socket, socket_path);
        let socket_meta = fs::symlink_metadata(&socket_path).unwrap();
        assert!(socket_meta.file_type().is_socket());
        assert_eq!(socket_meta.permissions().mode() & 0o7777, 0o600);
        assert_eq!(acquire_instance_in(&dir).err(), Some(0));
        drop(listener);
        drop(lock);

        fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o644)).unwrap();
        let (lock, listener, _) = acquire_instance_in(&dir).unwrap();
        assert_eq!(
            fs::metadata(&lock_path).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        drop(listener);
        drop(lock);

        fs::remove_file(&lock_path).unwrap();
        let target = tmp.join("target");
        fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, &lock_path).unwrap();
        assert_eq!(acquire_instance_in(&dir).err(), Some(1));
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert!(fs::symlink_metadata(&lock_path).unwrap().file_type().is_symlink());
        fs::remove_file(&lock_path).unwrap();

        fs::create_dir(&lock_path).unwrap();
        assert_eq!(acquire_instance_in(&dir).err(), Some(1));
        assert!(lock_path.is_dir());
        fs::remove_dir(&lock_path).unwrap();

        fs::remove_file(&socket_path).unwrap();
        fs::write(&socket_path, "keep").unwrap();
        assert_eq!(acquire_instance_in(&dir).err(), Some(1));
        assert_eq!(fs::read_to_string(&socket_path).unwrap(), "keep");
        assert_eq!(
            fs::metadata(&lock_path).unwrap().uid(),
            unsafe { libc::geteuid() }
        );
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn notify_existing_waits_for_server_ack() {
        let dir = std::env::temp_dir().join(format!(
            "health-widget-ipc-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("instance.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 64];
            let n = stream.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"settings\n");
            stream.write_all(b"ok\n").unwrap();
        });
        assert!(notify_existing(&path));
        server.join().unwrap();
        assert!(!notify_existing(&path));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_encodes_argb_and_rgb() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill(Color::rgba(16, 32, 48, 128));
        assert_eq!(canvas.to_x11_bytes(false), vec![48, 32, 16, 0]);
        let pm = canvas.to_x11_bytes(true);
        assert_eq!(pm[3], 128);
        assert_eq!(pm[0], 24);
        assert_eq!(pm[1], 16);
        assert_eq!(pm[2], 8);
    }

    #[test]
    fn hidden_widgets_do_not_poll_readings() {
        assert!(!should_update_readings(true, 100.0, 50.0));
        assert!(!should_update_readings(false, 100.0, 101.0));
        assert!(should_update_readings(false, 100.0, 100.0));
    }

    #[test]
    fn infinite_tick_timeout_does_not_wake_every_second() {
        assert_eq!(poll_timeout_ms(f64::INFINITY, 100.0), i32::MAX);
        assert_eq!(poll_timeout_ms(100.5, 100.0), 500);
        assert_eq!(poll_timeout_ms(101.0, 100.0), 1000);
        assert_eq!(poll_timeout_ms(99.0, 100.0), 0);
    }
}
