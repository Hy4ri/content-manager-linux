//! The main window: Quick Drive, Cars, Tracks, Install and Settings pages.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ac_core::content::{self, Car, TrackEntry, Weather};
use ac_core::csp::{self, WeatherFxInfo};
use ac_core::csp_releases::{self, CspManifest, CspReleaseInfo, ReleaseTag};
use ac_core::game_cfg::{self, GameConfig, Kind, Setting, Tab};
use ac_core::health::{HealthReport, Severity};
use ac_core::presets::{self, Preset};
use ac_core::race::{self, Conditions, DriftStart, Mode, Opponent, QuickDrive};
use ac_core::settings::{PickerView, Settings};
use ac_core::doctor::{self, CheckStatus, CspBackup, DoctorReport};
use ac_core::{acd, install, launch, mods, paths, update};
use gpui::{
    App, Bounds, BoxShadow, ClickEvent, ClipboardItem, Context, Div, Entity, ExternalPaths,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PathPromptOptions, Pixels,
    ScrollHandle, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window, canvas,
    deferred, div, img, linear_color_stop, linear_gradient, point, prelude::*, px, relative,
    transparent_black, uniform_list,
};

use crate::apps_view::{AppsNavigate, AppsTarget, AppsView};
use crate::browser_downloads::{download_base_dir, manage_archives};
use crate::browser_tabs::BrowserTabs as BrowserView;
use crate::browser_view::PreviewDownload;
use crate::content_sort::{CarSort, TrackSort};
use crate::csp_view::CspView;
use crate::events_view::{EventsView, Running};
use crate::icons;
use crate::mods_view::{ModsChanged, ModsNavigate, ModsTarget, ModsView};
use crate::nav::{InputDevice, NavAction, PadKind};
use crate::online_view::{
    Installed, LaunchConfig, OnlineActivity, OnlineView, OpenBrowser, Source as OnlineSource,
};
use crate::replays_view::{
    OpenSetupLink, ReplayLaunchConfig, ReplaysView, Source as ReplaysSource,
};
use crate::setups_view::SetupsView;
use crate::text_input::TextInput;
use crate::theme;
use crate::widgets::{
    BadgeTone, SwitchSubTab, badge, button, button_icon, button_icon_pad, button_pad, car_badge,
    check_pill, chip, danger_button, field, filter_pill, focus_ring, focus_ring_card,
    focus_ring_card_bordered, group_card, group_header, h_scroller, hint, hint_bar, icon_button,
    pad_badge, panel, picture,
    primary_button_disabled, primary_button_icon, section_title, segmented, shorten_path,
    stat_tile, sub_tabs, track_map,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    QuickDrive,
    Presets,
    Cars,
    Setups,
    Tracks,
    Career,
    SpecialEvents,
    Replays,
    PersonalBests,
    Results,
    Install,
    InstalledMods,
    Apps,
    Browser,
    Game,
    Csp,
    Settings,
    Online,
    OnlineFavourites,
    OnlineRecent,
}

/// Top-level tabs in bar order; L1/R1 walk these. Each tab owns one or more pages, and
/// L2/R2 walk the pages inside the active tab (shown as a sub-tab strip when there are several).
const TABS: [(&str, &[Page]); 9] = [
    ("Drive", &[Page::QuickDrive, Page::Presets]),
    ("Online", &[Page::Online, Page::OnlineFavourites, Page::OnlineRecent]),
    ("Garage", &[Page::Cars, Page::Setups]),
    ("Tracks", &[Page::Tracks]),
    ("Career", &[Page::Career]),
    ("Events", &[Page::SpecialEvents]),
    ("Replays", &[Page::Replays, Page::PersonalBests, Page::Results]),
    ("Mods", &[Page::Browser, Page::Install, Page::InstalledMods, Page::Apps]),
    ("Settings", &[Page::Game, Page::Csp, Page::Settings]),
];

fn tab_icon(index: usize) -> &'static [u8] {
    match index {
        0 => icons::DRIVE,
        1 => icons::ONLINE,
        2 => icons::GARAGE,
        3 => icons::TRACKS,
        4 => icons::CAREER,
        5 => icons::EVENTS,
        6 => icons::REPLAYS,
        7 => icons::MODS,
        _ => icons::SETTINGS,
    }
}

fn game_tab_icon(tab: Tab) -> &'static [u8] {
    match tab {
        Tab::Video => icons::MONITOR,
        Tab::Audio => icons::VOLUME,
        Tab::Assists => icons::SHIELD,
        Tab::Gameplay => icons::SLIDERS,
        Tab::Controls => icons::GAMEPAD,
        Tab::Keys => icons::KEYBOARD,
    }
}

fn page_label(page: Page) -> &'static str {
    match page {
        Page::Browser => "Get mods",
        Page::Install => "Install",
        Page::InstalledMods => "Installed",
        Page::Apps => "Apps",
        Page::Game => "Game",
        Page::Csp => "CSP",
        Page::Settings => "App",
        Page::Online => "Servers",
        Page::OnlineFavourites => "Favourites",
        Page::OnlineRecent => "Recent",
        Page::QuickDrive => "Drive",
        Page::Presets => "Presets",
        Page::Cars => "Cars",
        Page::Setups => "Setups",
        Page::Tracks => "Tracks",
        Page::Career => "Career",
        Page::SpecialEvents => "Events",
        Page::Replays => "Replays",
        Page::PersonalBests => "Personal Bests",
        Page::Results => "History",
    }
}

/// The Replays view's sub-page source.
fn replays_source(page: Page) -> Option<ReplaysSource> {
    match page {
        Page::Replays => Some(ReplaysSource::Saved),
        Page::PersonalBests => Some(ReplaysSource::PersonalBests),
        Page::Results => Some(ReplaysSource::History),
        _ => None,
    }
}

/// The Online view's list for an Online sub-page.
fn online_source(page: Page) -> Option<OnlineSource> {
    match page {
        Page::Online => Some(OnlineSource::Lobby),
        Page::OnlineFavourites => Some(OnlineSource::Favourites),
        Page::OnlineRecent => Some(OnlineSource::Recent),
        _ => None,
    }
}

fn tab_of(page: Page) -> usize {
    TABS.iter().position(|(_, pages)| pages.contains(&page)).unwrap_or(0)
}

/// One focusable row on the Drive page, in top-to-bottom order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DriveRow {
    Car,
    Track,
    Mode,
    Minutes,
    PracticeMinutes,
    QualifyingMinutes,
    Laps,
    DragMatches,
    DriftStart,
    Opponents,
    AiGrid,
    Ai,
    AiAggression,
    Grid,
    Penalties,
    WeatherPlan,
    Weather,
    Time,
    TimeSpeed,
    Temp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerKind {
    Car,
    Track,
    GridAdd,
    GridReplace(usize),
    InstallCar(usize),
}

impl PickerKind {
    pub(crate) fn is_car(self) -> bool {
        matches!(
            self,
            Self::Car | Self::GridAdd | Self::GridReplace(_) | Self::InstallCar(_)
        )
    }
}

const PICK_CARD_MIN_W: f32 = 200.;
const PICK_LIST_CARD_H: f32 = 96.;
const PICK_LIST_ROW_H: f32 = PICK_LIST_CARD_H + 8.;
const BRAND_CARD_H: f32 = 104.;

#[derive(Clone, Copy)]
struct PickerLayout {
    cols: usize,
    card_w: f32,
    img_h: f32,
    card_h: f32,
    row_h: f32,
}

fn grid_step(name: &str, pos: usize, len: usize, cols: usize) -> Option<usize> {
    match name {
        "DPAD_UP" if pos >= cols => Some(pos - cols),
        "DPAD_DOWN" if pos + cols < len => Some(pos + cols),
        "DPAD_LEFT" if pos > 0 => Some(pos - 1),
        "DPAD_RIGHT" if pos + 1 < len => Some(pos + 1),
        _ => None,
    }
}

/// Columns and card width that fill a responsive picker grid of `viewport_w` (24 px side padding, 12 px gaps).
fn picker_geometry(viewport_w: f32) -> (usize, f32) {
    let avail = (viewport_w - 48.).max(PICK_CARD_MIN_W);
    let cols = (((avail + 12.) / (PICK_CARD_MIN_W + 12.)).floor() as usize).max(1);
    (cols, (avail - 12. * (cols as f32 - 1.)) / cols as f32)
}

fn picker_layout(viewport_w: f32, view: PickerView) -> PickerLayout {
    let avail = (viewport_w - 48.).max(PICK_CARD_MIN_W);
    if view.is_list() {
        return PickerLayout {
            cols: 1,
            card_w: avail,
            img_h: 76.,
            card_h: PICK_LIST_CARD_H,
            row_h: PICK_LIST_ROW_H,
        };
    }
    let cols = match view {
        PickerView::Grid3 => 3,
        PickerView::Grid4 => 4,
        PickerView::Grid5 => 5,
        PickerView::GridAuto | PickerView::List => {
            (((avail + 12.) / (PICK_CARD_MIN_W + 12.)).floor() as usize).max(1)
        }
    };
    let card_w = ((avail - 12. * (cols as f32 - 1.)) / cols as f32).max(140.);
    let img_h = ((card_w - 16.) * 9. / 16.).clamp(108., 220.);
    let card_h = img_h + 68.;
    PickerLayout {
        cols,
        card_w,
        img_h,
        card_h,
        row_h: card_h + 12.,
    }
}

fn car_spec<'a>(car: &'a Car, key: &str) -> Option<&'a str> {
    car.specs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty() && !matches!(*v, "--" | "?" | "-"))
}

pub(crate) fn format_track_length(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.chars().any(|c| c.is_ascii_alphabetic()) {
        trimmed.to_string()
    } else {
        format!("{trimmed} m")
    }
}

/// Height of the single-row top bar (52 px) and unified footer bar (48 px) plus borders.
const CHROME_H: f32 = theme::TOP_BAR_H + theme::FOOTER_H + 2.;
/// Fixed width of the Drive page's session column.
const DRIVE_SESSION_W: f32 = 420.;
/// Time-of-day slider: arrow/d-pad step and the snap used while dragging with the mouse.
const TIME_STEP_PAD: u32 = 15 * 60;
const TIME_STEP_DRAG: u32 = 5 * 60;
/// Hour labels under the time slider; must span `race::TIME_MIN..=TIME_MAX` (or 00:00..=24:00 for CSP) evenly.
const TIME_TICKS: [&str; 6] = ["08:00", "10:00", "12:00", "14:00", "16:00", "18:00"];
const TIME_TICKS_24H: [&str; 7] = ["00:00", "04:00", "08:00", "12:00", "16:00", "20:00", "24:00"];
const TIME_MULTIPLIERS: &[f64] = &[0.0, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0];
/// Weather dropdown geometry, used to decide whether it opens below or above its button.
const WEATHER_ROW_H: f32 = 34.;
const WEATHER_MENU_PAD: f32 = 6.;
const WEATHER_MENU_MIN_W: f32 = 240.;
/// Car card chrome height plus Drive's compact top sub-header row (measured at 1360x768).
const DRIVE_CAR_CHROME_H: f32 = 50. + 24. + 74. + 16. + 42.;

/// Car picture and track thumbnail heights that fill the Drive page's left column.
///
/// The car picture takes all height that the track card does not use, but stays
/// no wider than the column at the 16:9 aspect of AC previews.
fn drive_geometry(viewport_w: f32, viewport_h: f32) -> (f32, f32) {
    let page_h = viewport_h - CHROME_H - 2. * 16.;
    let track_h = (page_h * 0.14).clamp(92., 132.);
    let left_w = viewport_w - SIDEBAR_W - 2. * 20. - 16. - DRIVE_SESSION_W - 24.;
    let car_h = (page_h - 12. - (track_h + 24.) - DRIVE_CAR_CHROME_H).min(left_w * 9. / 16.).max(170.);
    (car_h, track_h)
}

/// Garage / Tracks detail pages: header card plus a media card (preview over a variant strip)
/// paired with an info card of the same height.
const DETAIL_HEADER_H: f32 = 68.;
const DETAIL_SIDE_MIN_W: f32 = 380.;
const DETAIL_SIDE_MAX_W: f32 = 640.;
/// Below this content width the info card drops under the media card.
const DETAIL_TWO_COL_MIN_W: f32 = 900.;
const STRIP_THUMB_W: f32 = 128.;
/// Cap for the track photo in the info card; the source previews are only ~200 px tall.
const TRACK_PHOTO_MAX_H: f32 = 240.;
const STRIP_LABEL_H: f32 = 22.;
/// Strip title row, gaps and one thumbnail row (picture, label, borders).
const STRIP_H: f32 = 20. + 8. + 8. + STRIP_THUMB_W * 9. / 16. + STRIP_LABEL_H + 2.;
/// Media card padding (`p_3`) plus its 1 px border.
const CARD_CHROME: f32 = 24. + 2.;

#[derive(Clone, Copy)]
struct DetailGeometry {
    two_col: bool,
    preview_h: f32,
    row_h: f32,
    side_w: f32,
}

/// Sizes the detail row so the preview fills the page height without scrolling at 1360x768 and up.
fn detail_geometry(viewport_w: f32, viewport_h: f32, has_strip: bool) -> DetailGeometry {
    let main_w = viewport_w - SIDEBAR_W - 2. * 16.;
    let two_col = main_w >= DETAIL_TWO_COL_MIN_W;
    let strip = if has_strip { STRIP_H } else { 0. };
    let row_h = (viewport_h - CHROME_H - 2. * 16. - DETAIL_HEADER_H - 12.).max(320.);
    if !two_col {
        let preview_h = ((main_w - CARD_CHROME) * 9. / 16.).clamp(180., 420.);
        return DetailGeometry { two_col, preview_h, row_h: preview_h + CARD_CHROME + strip, side_w: main_w };
    }
    // The media card hugs a 16:9 preview that fills the page height; the info card takes
    // the leftover width, so neither card shows letterbox bands or dead columns.
    let by_height = row_h - CARD_CHROME - strip;
    let by_width = (main_w - 12. - DETAIL_SIDE_MIN_W - CARD_CHROME) * 9. / 16.;
    let preview_h = by_height.min(by_width).max(180.);
    let side_w = (main_w - 12. - (preview_h * 16. / 9. + CARD_CHROME)).clamp(DETAIL_SIDE_MIN_W, DETAIL_SIDE_MAX_W);
    DetailGeometry {
        two_col,
        preview_h,
        row_h: preview_h + CARD_CHROME + strip,
        side_w,
    }
}

/// Common "Track - " head of sibling layout names, cut at the last separator so words stay whole.
fn shared_name_prefix(names: &[&str]) -> String {
    let Some(first) = names.first() else { return String::new() };
    let mut n = first.len();
    for name in &names[1..] {
        n = n.min(first.bytes().zip(name.bytes()).take_while(|(a, b)| a == b).count());
    }
    while !first.is_char_boundary(n) {
        n -= 1;
    }
    let head = &first[..n];
    head.rfind(" - ").map(|i| head[..i + 3].to_owned()).unwrap_or_default()
}

fn layout_short_name(prefix: &str, name: &str) -> String {
    let short = name.strip_prefix(prefix).unwrap_or(name).trim();
    if short.is_empty() { name.to_owned() } else { short.to_owned() }
}

fn tag_list(tags: &[String]) -> Div {
    div().flex().flex_wrap().gap_1p5().children(tags.iter().map(|t| {
        div()
            .px_2()
            .py_0p5()
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::muted())
            .child(t.clone())
    }))
}

/// Next list index after moving `delta` rows, clamped; starts at the top with no selection.
fn step_index(pos: Option<usize>, delta: isize, len: usize) -> usize {
    match pos {
        None => 0,
        Some(p) => (p as isize + delta).clamp(0, len as isize - 1) as usize,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModeKind {
    Practice,
    Hotlap,
    TrackDay,
    Race,
    RaceWeekend,
    Drift,
    Drag,
}

impl ModeKind {
    const ALL: [Self; 7] = [
        Self::Practice,
        Self::Hotlap,
        Self::TrackDay,
        Self::Race,
        Self::RaceWeekend,
        Self::Drift,
        Self::Drag,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Practice => "Practice",
            Self::Hotlap => "Hotlap",
            Self::TrackDay => "Track Day",
            Self::Race => "Race",
            Self::RaceWeekend => "Weekend",
            Self::Drift => "Drift",
            Self::Drag => "Drag",
        }
    }

    fn tagline(self) -> &'static str {
        match self {
            Self::Practice => "Open solo session",
            Self::Hotlap => "Flying-start timed laps",
            Self::TrackDay => "Open pit lane with AI traffic",
            Self::Race => "Standing-start single race",
            Self::RaceWeekend => "Practice, Qualifying & Race",
            Self::Drift => "Score drift points",
            Self::Drag => "Head-to-head strip runs",
        }
    }

    pub(crate) fn has_ai(self) -> bool {
        matches!(self, Self::TrackDay | Self::Race | Self::RaceWeekend | Self::Drag)
    }
}

struct CarBrand {
    name: String,
    badge: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Content {
    pub(crate) cars: Vec<Car>,
    pub(crate) tracks: Vec<TrackEntry>,
    weather: Vec<Weather>,
    pub(crate) csp_wfx: WeatherFxInfo,
    car_search: Vec<String>,
    car_brands: Vec<CarBrand>,
    track_search: Vec<String>,
}

impl Content {
    fn scan(root: &std::path::Path) -> Self {
        let cars = content::scan_cars(root);
        let mut brands = BTreeMap::new();
        for car in &cars {
            let name = car.brand_name();
            let brand = brands
                .entry(name.to_lowercase())
                .or_insert_with(|| CarBrand {
                    name: name.to_owned(),
                    badge: None,
                });
            if brand.badge.is_none() {
                brand.badge.clone_from(&car.badge);
            }
        }
        let mut car_brands: Vec<_> = brands.into_values().collect();
        car_brands.sort_by(|a, b| content::natural_cmp(&a.name, &b.name));
        let tracks = content::track_entries(&content::scan_tracks(root));
        Content {
            car_search: cars.iter().map(|c| c.search_text()).collect(),
            car_brands,
            track_search: tracks.iter().map(|t| t.search_text()).collect(),
            weather: content::scan_weather(root),
            csp_wfx: csp::detect_weather_fx(root),
            cars,
            tracks,
        }
    }
}

struct InstallState {
    root: PathBuf,
    archive: PathBuf,
    items: Vec<install::Item>,
}

enum CspActivity {
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Message(String),
}

struct CspProgressShared {
    downloaded: AtomicU64,
    total: AtomicU64,
    stage: AtomicU8,
    done: AtomicBool,
}

impl CspProgressShared {
    fn new(expected_size: Option<u64>) -> Self {
        Self {
            downloaded: AtomicU64::new(0),
            total: AtomicU64::new(expected_size.unwrap_or(0)),
            stage: AtomicU8::new(0),
            done: AtomicBool::new(false),
        }
    }
}

fn fmt_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn fmt_relative_age(unix_secs: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let delta = now.saturating_sub(unix_secs);
    if delta < 60 {
        "just now".into()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else {
        format!("{}d ago", delta / 86_400)
    }
}

const APP_ICON_PNG: &[u8] = include_bytes!("../../../packaging/icons/cm-rs-64.png");
const SUPPORT_URL: &str = "https://ko-fi.com/m_5_7";

pub struct CmApp {
    app_icon: Arc<gpui::Image>,
    /// A newer GitHub release found at launch; `None` until found or after dismissing.
    new_release: Option<update::Release>,
    /// Support-the-project Ko-fi dialog state.
    support_open: bool,
    support_focus: usize,
    support_copied: bool,
    support_copied_gen: u64,
    settings: Settings,
    ac_root: Option<PathBuf>,
    pub(crate) content: Arc<Content>,
    loading: bool,
    page: Page,
    browser: Option<Entity<BrowserView>>,
    events: Option<Entity<EventsView>>,
    mods_view: Option<Entity<ModsView>>,
    apps_view: Option<Entity<AppsView>>,
    csp_view: Option<Entity<CspView>>,
    online: Option<Entity<OnlineView>>,
    replays_view: Option<Entity<ReplaysView>>,
    setups_view: Option<Entity<SetupsView>>,
    presets: Vec<Preset>,
    preset_name_input: Entity<TextInput>,
    preset_save_open: bool,
    preset_confirm_delete: Option<String>,

    car: Option<usize>,
    pub(crate) skin: usize,
    track: Option<usize>,
    car_filter: Entity<TextInput>,
    track_filter: Entity<TextInput>,
    cars_view: Vec<usize>,
    car_scroll: UniformListScrollHandle,
    track_scroll: UniformListScrollHandle,
    /// Controller navigation task and which Quick Drive list the D-pad drives.
    pad_nav: Option<gpui::Task<()>>,
    uri_listener: Option<gpui::Task<()>>,
    /// The press that finishes a bind capture is also seen by the nav reader; ignore it until this time.
    pad_mute_until: Option<std::time::Instant>,
    root_focus: FocusHandle,
    drive_focus: usize,
    pub(crate) picker: Option<PickerKind>,
    picker_focus: usize,
    picker_scroll: UniformListScrollHandle,
    picker_viewport_w: f32,
    skin_strip: gpui::ScrollHandle,
    layout_strip: gpui::ScrollHandle,
    /// Last device that produced input; decides focus-ring visibility.
    pub(crate) input_device: InputDevice,
    /// Currently connected controller (if any); decides inline controller button badges and hints.
    connected_pad: Option<PadKind>,
    car_brand: Option<String>,
    car_issues_only: bool,
    track_issues_only: bool,
    brand_menu_focus: Option<usize>,
    brand_menu_scroll: UniformListScrollHandle,
    tracks_view: Vec<usize>,
    car_sort: CarSort,
    track_sort: TrackSort,
    car_sort_desc: bool,
    track_sort_desc: bool,
    sort_menu_open: bool,
    sort_menu_focus: usize,
    view_menu_open: bool,
    view_menu_focus: usize,
    last_car_grid: PickerView,
    last_track_grid: PickerView,

    pub(crate) mode: ModeKind,
    practice_minutes: u32,
    trackday_minutes: u32,
    weekend_practice: u32,
    weekend_qualifying: u32,
    laps: u32,
    drag_matches: u32,
    drift_start: DriftStart,
    pub(crate) opponents: u32,
    pub(crate) ai_level: u32,
    pub(crate) ai_aggression: u32,
    pub(crate) start_position: u32,
    pub(crate) custom_grid: bool,
    pub(crate) custom_opponents: Vec<Opponent>,
    pub(crate) grid_editor_open: bool,
    pub(crate) grid_editor_focus: usize,
    pub(crate) grid_editor_scroll: ScrollHandle,
    time_seconds: u32,
    time_multiplier: f64,
    ambient: i32,
    weather_id: String,
    /// Active WeatherFX controller ID (`Some("base")`, `Some("base-live")`, `Some("pure")`, ...) or `None` for classic AC presets.
    weather_controller: Option<String>,
    /// Selected CSP `ac.WeatherType` ID (0..=32) when using a WeatherFX static controller.
    csp_weather_type: i32,
    wfx_initialized: bool,
    penalties: bool,
    /// Weather dropdown on the Drive page: `Some(focused option)` while open.
    pub(crate) weather_menu: Option<usize>,
    weather_scroll: ScrollHandle,
    /// WeatherFX controller/plan dropdown on the Drive page: `Some(focused option)` while open.
    pub(crate) wfx_ctrl_menu: Option<usize>,
    wfx_ctrl_scroll: ScrollHandle,
    /// Last painted bounds of the weather/plan buttons and time slider rail (window coordinates).
    weather_anchor: Rc<Cell<Bounds<Pixels>>>,
    wfx_ctrl_anchor: Rc<Cell<Bounds<Pixels>>>,
    drive_right_scroll: ScrollHandle,
    time_rail: Rc<Cell<Bounds<Pixels>>>,
    time_dragging: bool,

    install: Option<InstallState>,
    install_queue: VecDeque<PathBuf>,
    install_generation: u64,
    busy: bool,
    status: Option<(String, bool)>,
    game_running: bool,

    in_root: Entity<TextInput>,
    in_driver: Entity<TextInput>,
    in_nation: Entity<TextInput>,
    in_proton: Entity<TextInput>,
    in_download_dir: Entity<TextInput>,
    in_discord_app_id: Entity<TextInput>,
    discord: ac_core::discord::RichPresence,
    download_usage: String,
    download_working: bool,
    download_clearing: bool,
    clear_download_confirm: Option<PathBuf>,
    doctor_report: Option<DoctorReport>,
    doctor_busy: bool,
    csp_installed: Option<(String, Option<u32>)>,
    csp_manifest: Option<CspManifest>,
    csp_cached_versions: HashSet<String>,
    csp_manifest_busy: bool,
    csp_manifest_error: Option<String>,
    csp_show_all_releases: bool,
    csp_info_cache: HashMap<String, CspReleaseInfo>,
    csp_info_loading: Option<String>,
    csp_expanded_info: Option<String>,
    csp_backups: Vec<CspBackup>,
    csp_rollback_confirm: Option<String>,
    csp_clear_backups_confirm: bool,
    csp_activity: Option<CspActivity>,
    csp_progress_task: Option<gpui::Task<()>>,

    game_cfg: Option<GameConfig>,
    game_error: Option<String>,
    game_tab: Tab,
    game_settings: Vec<Setting>,
    /// Index into [`game_cfg::BINDS`] waiting for a key press.
    capturing: Option<usize>,
    capture_focus: FocusHandle,
    /// Index into [`game_cfg::BINDS`] waiting for a controller button, and the task reading it.
    pad_capturing: Option<usize>,
    pad_task: Option<gpui::Task<()>>,
}

/// Left chrome width; the sidebar is gone (top tab bar), kept so page-width maths stays explicit.
pub(crate) const SIDEBAR_W: f32 = 0.;
fn count_label(shown: usize, total: usize, noun: &str) -> String {
    if shown == total {
        format!("{total} {noun}")
    } else {
        format!("{shown} of {total} {noun}")
    }
}

/// Title + muted subtitle, both truncated with an ellipsis.
///
/// GPUI caches the first measurement of nowrap text, and inside flex layouts
/// that first pass has no width limit, so `truncate` only works when the
/// text's own box has a fixed pixel width. Pass it when known (list rows);
/// `None` fills the remaining space and simply clips.
fn two_lines(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    width: Option<f32>,
) -> gpui::Div {
    let line = |d: gpui::Div| match width {
        Some(w) => d.w(px(w)),
        None => d.w_full(),
    };
    div()
        .flex()
        .flex_col()
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_shrink_0(),
            None => d.flex_1().min_w_0(),
        })
        .child(line(div()).text_sm().truncate().child(title.into()))
        .child(
            line(div())
                .text_xs()
                .text_color(theme::muted())
                .truncate()
                .child(sub.into()),
        )
}

const INSTALL_MAX_W: f32 = theme::CONTENT_MAX_W;
const SETTINGS_MAX_W: f32 = theme::CONTENT_MAX_W;

/// Horizontal space a `panel()` takes from its content: `p_3` on both sides plus the border.
const PANEL_INSET: f32 = 2. * 12. + 2.;

/// Width for wrapping text inside a page column that is `p_4` padded and
/// capped at `max_w`.
///
/// GPUI measures text once and caches the result, so text that wraps in a
/// flex layout keeps its unwrapped (one line) height and spills over what
/// follows. A definite pixel width makes the first measurement the right one.
fn text_w(main_w: f32, max_w: f32) -> f32 {
    (main_w.min(max_w) - 2. * 16.).max(120.)
}

fn settings_column() -> Div {
    div().w_full().max_w(px(SETTINGS_MAX_W + 32.)).mx_auto().px_4()
}

/// A text input that takes the remaining width of a row.
///
/// The wrapper must be a flex container: under a plain block wrapper the
/// input's `w_full` resolves before the flex item has grown and collapses to
/// a few pixels.
fn grow_input(input: Entity<TextInput>) -> gpui::Div {
    div().flex().flex_1().min_w_0().child(input)
}

fn fmt_time(seconds: u32) -> String {
    if seconds >= 24 * 3600 {
        return "24:00".into();
    }
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn fmt_time_mult(mult: f64) -> String {
    if mult <= 0.0 {
        "Static".into()
    } else if (mult - mult.round()).abs() < 0.05 {
        format!("{:.0}×", mult.round())
    } else {
        format!("{mult:.1}×")
    }
}

impl CmApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (settings, settings_error) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(e) => (
                Settings::default(),
                Some(format!(
                    "Settings could not be loaded: {e:#}. Fix the file and restart."
                )),
            ),
        };
        let ac_root = settings
            .ac_root
            .clone()
            .filter(|p| paths::is_ac_root(p))
            .or_else(paths::find_ac_root);

        let car_filter = cx.new(|cx| TextInput::new(cx, "Search cars…", ""));
        let track_filter = cx.new(|cx| TextInput::new(cx, "Search tracks…", ""));
        cx.observe(&car_filter, |this, _, cx| this.refilter(cx))
            .detach();
        cx.observe(&track_filter, |this, _, cx| this.refilter(cx))
            .detach();

        let root_text = ac_root
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let in_root = cx.new(|cx| TextInput::new(cx, "Assetto Corsa folder", root_text));
        let in_driver =
            cx.new(|cx| TextInput::new(cx, "Driver name", settings.driver_name.clone()));
        let in_nation = cx.new(|cx| TextInput::new(cx, "ITA", settings.nationality.clone()));
        let proton_text = settings
            .proton
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let in_proton = cx.new(|cx| TextInput::new(cx, "Auto-detect", proton_text));
        let download_text = settings.download_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let in_download_dir = cx.new(|cx| TextInput::new(cx, "Default cache directory", download_text));
        let in_discord_app_id = cx.new(|cx| TextInput::new(cx, "Discord Application ID", settings.discord_app_id.clone()));
        let discord = ac_core::discord::RichPresence::new(settings.discord_rpc, settings.discord_app_id.clone());
        discord.set(Some(ac_core::discord::Presence::idle()));

        let last = settings.last_quick_drive.clone().unwrap_or_default();
        let mut practice_minutes = 0u32;
        let mut trackday_minutes = 0u32;
        let mut weekend_practice = 15u32;
        let mut weekend_qualifying = 15u32;
        let mut laps = 5u32;
        let mut drag_matches = 10u32;
        let mut drift_start = DriftStart::Pit;
        let mut opponents = 7u32;
        let mut ai_level = 95u32;
        let mut start_position = 8u32;
        let mode = match last.mode {
            Mode::Practice { minutes } => {
                practice_minutes = minutes;
                ModeKind::Practice
            }
            Mode::Hotlap => ModeKind::Hotlap,
            Mode::TrackDay {
                minutes,
                opponents: o,
                ai_level: ai,
            } => {
                trackday_minutes = minutes;
                opponents = o.clamp(1, 40);
                ai_level = ai.clamp(50, 100);
                ModeKind::TrackDay
            }
            Mode::Race {
                laps: l,
                opponents: o,
                ai_level: ai,
                starting_position: sp,
            } => {
                laps = l.clamp(1, 200);
                opponents = o.clamp(1, 40);
                ai_level = ai.clamp(50, 100);
                start_position = sp.clamp(1, opponents + 1);
                ModeKind::Race
            }
            Mode::RaceWeekend {
                practice_minutes: pm,
                qualifying_minutes: qm,
                laps: l,
                opponents: o,
                ai_level: ai,
            } => {
                weekend_practice = pm.min(120);
                weekend_qualifying = qm.clamp(5, 120);
                laps = l.clamp(1, 200);
                opponents = o.clamp(1, 40);
                ai_level = ai.clamp(50, 100);
                ModeKind::RaceWeekend
            }
            Mode::Drift { start } => {
                drift_start = start;
                ModeKind::Drift
            }
            Mode::Drag {
                matches,
                ai_level: ai,
            } => {
                drag_matches = matches.clamp(1, 50);
                ai_level = ai.clamp(50, 100);
                ModeKind::Drag
            }
        };
        let c = if last.conditions.weather_id.is_empty() {
            Conditions::default()
        } else {
            last.conditions.clone()
        };
        let custom_grid = last.custom_grid && !last.opponents.is_empty();
        let custom_opponents = if custom_grid {
            last.opponents.clone()
        } else {
            Vec::new()
        };
        let ai_aggression = last.ai_aggression.min(100);
        let weather_controller = c.weather_controller.clone();
        let csp_weather_type = c.csp_weather_type.unwrap_or(15);
        let wfx_initialized = c.weather_controller.is_some() || c.csp_weather_type.is_some();

        let last_car_grid = if settings.car_picker_view.is_list() {
            PickerView::default()
        } else {
            settings.car_picker_view
        };
        let last_track_grid = if settings.track_picker_view.is_list() {
            PickerView::default()
        } else {
            settings.track_picker_view
        };
        let mut this = Self {
            app_icon: Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                APP_ICON_PNG.to_vec(),
            )),
            new_release: None,
            support_open: false,
            support_focus: 0,
            support_copied: false,
            support_copied_gen: 0,
            page: if ac_root.is_some() {
                Page::QuickDrive
            } else {
                Page::Settings
            },
            browser: None,
            events: None,
            mods_view: None,
            apps_view: None,
            csp_view: None,
            online: None,
            replays_view: None,
            setups_view: None,
            presets: presets::load().unwrap_or_default(),
            preset_name_input: cx.new(|cx| TextInput::new(cx, "Preset name (optional)", "")),
            preset_save_open: false,
            preset_confirm_delete: None,
            settings,
            ac_root,
            content: Arc::default(),
            loading: false,
            car: None,
            skin: 0,
            track: None,
            car_filter,
            track_filter,
            cars_view: Vec::new(),
            car_scroll: UniformListScrollHandle::new(),
            track_scroll: UniformListScrollHandle::new(),
            pad_nav: None,
            uri_listener: None,
            pad_mute_until: None,
            root_focus: cx.focus_handle(),
            drive_focus: 0,
            last_car_grid,
            last_track_grid,
            picker: None,
            picker_focus: 0,
            picker_scroll: UniformListScrollHandle::new(),
            picker_viewport_w: 1360.,
            skin_strip: gpui::ScrollHandle::new(),
            layout_strip: gpui::ScrollHandle::new(),
            input_device: InputDevice::default(),
            connected_pad: PadKind::from_env(),
            car_brand: None,
            car_issues_only: false,
            track_issues_only: false,
            brand_menu_focus: None,
            brand_menu_scroll: UniformListScrollHandle::new(),
            tracks_view: Vec::new(),
            car_sort: CarSort::default(),
            track_sort: TrackSort::default(),
            car_sort_desc: false,
            track_sort_desc: false,
            sort_menu_open: false,
            sort_menu_focus: 0,
            view_menu_open: false,
            view_menu_focus: 0,
            mode,
            practice_minutes,
            trackday_minutes,
            weekend_practice,
            weekend_qualifying,
            laps,
            drag_matches,
            drift_start,
            opponents,
            ai_level,
            ai_aggression,
            start_position,
            custom_grid,
            custom_opponents,
            grid_editor_open: false,
            grid_editor_focus: 0,
            grid_editor_scroll: ScrollHandle::new(),
            time_seconds: c.time_seconds,
            time_multiplier: if c.time_multiplier >= 0.0 { c.time_multiplier } else { 1.0 },
            ambient: c.ambient_c as i32,
            weather_id: c.weather_id,
            weather_controller,
            csp_weather_type,
            wfx_initialized,
            penalties: last.penalties || last.car_id.is_empty(),
            weather_menu: None,
            weather_scroll: ScrollHandle::new(),
            wfx_ctrl_menu: None,
            wfx_ctrl_scroll: ScrollHandle::new(),
            weather_anchor: Rc::default(),
            wfx_ctrl_anchor: Rc::default(),
            drive_right_scroll: ScrollHandle::new(),
            time_rail: Rc::default(),
            time_dragging: false,
            install: None,
            install_queue: VecDeque::new(),
            install_generation: 0,
            busy: false,
            status: None,
            game_running: false,
            in_root,
            in_driver,
            in_nation,
            in_proton,
            in_download_dir,
            in_discord_app_id,
            discord,
            download_usage: "Not measured yet".into(),
            download_working: false,
            download_clearing: false,
            clear_download_confirm: None,
            doctor_report: None,
            doctor_busy: false,
            csp_installed: None,
            csp_manifest: csp_releases::load_cached_manifest(),
            csp_cached_versions: HashSet::new(),
            csp_manifest_busy: false,
            csp_manifest_error: None,
            csp_show_all_releases: false,
            csp_info_cache: HashMap::new(),
            csp_info_loading: None,
            csp_expanded_info: None,
            csp_backups: Vec::new(),
            csp_rollback_confirm: None,
            csp_clear_backups_confirm: false,
            csp_activity: None,
            csp_progress_task: None,
            game_cfg: None,
            game_error: None,
            game_tab: Tab::Video,
            game_settings: game_cfg::settings(),
            capturing: None,
            capture_focus: cx.focus_handle(),
            pad_capturing: None,
            pad_task: None,
        };
        if this.ac_root.is_none() {
            this.status = Some((
                "Assetto Corsa wasn't found. Set its folder in Settings.".into(),
                true,
            ));
        }
        if let Some(error) = settings_error {
            this.page = Page::Settings;
            this.status = Some((error, true));
        } else {
            this.reload(cx);
        }
        this.refresh_download_usage(cx);
        this.refresh_doctor_state(cx);
        this.check_for_update(cx);
        this
    }

    /// Asks GitHub once per launch; failures (offline, rate limit) only go to the log.
    fn check_for_update(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check(env!("CARGO_PKG_VERSION")) })
                .await;
            match result {
                Ok(Some(release)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.new_release = Some(release);
                        cx.notify();
                    });
                }
                Ok(None) => {}
                Err(e) => eprintln!("update check failed: {e:#}"),
            }
        })
        .detach();
    }

    /// Top-right pill linking to the release page, with a dismiss button.
    fn update_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        let release = self.new_release.as_ref()?;
        let url = release.url.clone();
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .rounded_full()
                .bg(theme::accent_soft())
                .border_1()
                .border_color(theme::accent_border())
                .text_color(theme::accent_text())
                .text_xs()
                .child(
                    div()
                        .id("update-open")
                        .px_3()
                        .py_1()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::accent_border()))
                        .rounded_l_full()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Update {} available", release.tag))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(e) = mods::open_url(&url) {
                                this.set_status(format!("{e:#}"), true, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id("update-dismiss")
                        .px_2()
                        .py_1()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::accent_border()))
                        .rounded_r_full()
                        .border_l_1()
                        .border_color(theme::accent_border())
                        .child(icons::icon(icons::CLOSE, 12.).text_color(theme::accent_text()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.new_release = None;
                            cx.notify();
                        })),
                ),
        )
    }

    fn open_support(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.support_open = true;
        self.support_focus = 0;
        self.support_copied = false;
        self.weather_menu = None;
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn close_support(&mut self, cx: &mut Context<Self>) {
        self.support_open = false;
        self.support_copied = false;
        cx.notify();
    }

    fn copy_support_link(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(SUPPORT_URL.to_string()));
        self.support_copied = true;
        self.support_copied_gen = self.support_copied_gen.wrapping_add(1);
        let generation = self.support_copied_gen;
        self.set_status("Copied Ko-fi link to clipboard", false, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.support_copied_gen == generation {
                    this.support_copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_support_in_browser(&mut self, cx: &mut Context<Self>) {
        match mods::open_url(SUPPORT_URL) {
            Ok(()) => {
                self.support_open = false;
                self.support_copied = false;
                self.set_status("Opened Ko-fi in browser", false, cx);
            }
            Err(e) => self.set_status(format!("{e:#}"), true, cx),
        }
    }

    /// Top-right button that opens the Ko-fi support dialog.
    fn support_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.support_open;
        div()
            .id("support-project")
            .role(gpui::Role::Button)
            .aria_label("Support the project")
            .flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .h(px(30.))
            .px_3()
            .rounded_full()
            .border_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .cursor_pointer()
            .when(open, |d| {
                d.bg(theme::accent_soft())
                    .border_color(theme::accent_border())
                    .text_color(theme::text())
            })
            .when(!open, |d| {
                d.bg(theme::raised())
                    .border_color(theme::border_strong())
                    .text_color(theme::text())
                    .hover(|s| {
                        s.bg(theme::accent_soft())
                            .border_color(theme::accent_border())
                    })
            })
            .child(icons::icon(icons::HEART, 13.).text_color(theme::accent()))
            .child("Support the project")
            .on_click(cx.listener(|this, _, window, cx| {
                if this.support_open {
                    this.close_support(cx);
                } else {
                    this.open_support(window, cx);
                }
            }))
    }

    /// Compact floating modal with the Ko-fi link, a Copy link button, and Open in browser.
    fn support_modal_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.support_open {
            return None;
        }
        let shows = self.input_device.shows_focus();
        let copied = self.support_copied;

        let copy_btn = focus_ring_card_bordered(
            div()
                .id("support-copy")
                .role(gpui::Role::Button)
                .aria_label("Copy link")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .min_h(px(theme::MIN_TARGET_H))
                .px_3()
                .py_1()
                .rounded(px(theme::RADIUS_SM))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(copied, |d| {
                    d.bg(theme::ok_soft()).text_color(theme::ok())
                })
                .when(!copied, |d| {
                    d.bg(theme::raised())
                        .text_color(theme::text())
                        .hover(|s| s.bg(theme::overlay()))
                })
                .child(
                    icons::icon(if copied { icons::CHECK } else { icons::COPY }, 14.).text_color(
                        if copied { theme::ok() } else { theme::muted() },
                    ),
                )
                .child(if copied { "Copied!" } else { "Copy link" })
                .on_click(cx.listener(|this, _, _, cx| this.copy_support_link(cx))),
            shows && self.support_focus == 0,
            if copied {
                theme::ok_border()
            } else {
                theme::border_strong()
            },
        );

        let open_focused = shows && self.support_focus == 1;
        let open_btn = primary_button_icon(
            "support-open-browser",
            icons::EXTERNAL_LINK,
            "Open in browser",
            None,
        )
        .flex_1()
        .border_1()
        .border_color(if open_focused {
            theme::text()
        } else {
            theme::accent()
        })
        .when(open_focused, |d| {
            d.shadow(vec![
                BoxShadow {
                    color: theme::text().into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: false,
                },
                BoxShadow {
                    color: theme::focus_glow().into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(10.),
                    spread_radius: px(2.),
                    inset: false,
                },
            ])
        })
        .on_click(cx.listener(|this, _, _, cx| this.open_support_in_browser(cx)));

        let card = div()
            .id("support-dialog")
            .role(gpui::Role::Dialog)
            .aria_label("Support the project")
            .w(px(420.))
            .max_w_full()
            .mx_4()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border_strong())
            .shadow(vec![BoxShadow {
                color: theme::shadow().into(),
                offset: point(px(0.), px(16.)),
                blur_radius: px(40.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(36.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::accent_soft())
                                    .border_1()
                                    .border_color(theme::accent_border())
                                    .child(
                                        icons::icon(icons::HEART, 17.)
                                            .text_color(theme::accent()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text())
                                            .child("Support the project"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::muted())
                                            .child("Ko-fi · Free & open source"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("support-close")
                            .role(gpui::Role::Button)
                            .aria_label("Close")
                            .size(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::RADIUS_SM))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::overlay()))
                            .child(icons::icon(icons::CLOSE, 14.).text_color(theme::muted()))
                            .on_click(cx.listener(|this, _, _, cx| this.close_support(cx))),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme::muted())
                    .child("If cm-rs helps you race on Linux, you can support ongoing development on Ko-fi."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::input_bg())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(SUPPORT_URL),
                    )
                    .when(copied, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::ok_soft())
                                .border_1()
                                .border_color(theme::ok_border())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::ok())
                                .child(icons::icon(icons::CHECK, 11.).text_color(theme::ok()))
                                .child("Copied"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .pt_1()
                    .child(copy_btn)
                    .child(open_btn),
            );

        Some(
            div()
                .id("support-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(theme::scrim())
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_support(cx)),
                )
                .child(card)
                .into_any_element(),
        )
    }

    // ---------- state ----------

    pub(crate) fn set_status(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.status = Some((text.into(), error));
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            return;
        };
        self.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let content = cx
                .background_executor()
                .spawn(async move { Content::scan(&root) })
                .await;
            this.update(cx, |this, cx| {
                this.content = Arc::new(content);
                if let Some(online) = &this.online {
                    let installed = Installed::new(&this.content.cars, &this.content.tracks);
                    online.update(cx, |v, cx| v.set_installed(installed, cx));
                }
                if let Some(replays) = &this.replays_view {
                    let content = this.content.clone();
                    replays.update(cx, |v, cx| v.set_content(content, cx));
                }
                if let Some(setups) = &this.setups_view {
                    let content = this.content.clone();
                    setups.update(cx, |v, cx| v.set_content(content, cx));
                }
                this.loading = false;
                this.restore_selection();
                this.refilter(cx);
                let n = (this.content.cars.len(), this.content.tracks.len());
                this.set_status(
                    format!("Loaded {} cars and {} track layouts", n.0, n.1),
                    false,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    fn restore_selection(&mut self) {
        let last = self.settings.last_quick_drive.clone().unwrap_or_default();
        let c = &self.content;
        self.car = c
            .cars
            .iter()
            .position(|x| x.id == last.car_id)
            .or_else(|| c.cars.iter().position(|x| !x.health.has_errors()))
            .or((!c.cars.is_empty()).then_some(0));
        self.skin = self
            .car
            .and_then(|i| c.cars[i].skins.iter().position(|s| s.id == last.skin_id))
            .unwrap_or(0);
        self.track = c
            .tracks
            .iter()
            .position(|t| t.track_id == last.track_id && t.layout.layout_id == last.layout_id)
            .or_else(|| c.tracks.iter().position(|t| !t.layout.health.has_errors()))
            .or((!c.tracks.is_empty()).then_some(0));
        if !c.weather.iter().any(|w| w.id == self.weather_id)
            && let Some(w) = c.weather.first()
        {
            self.weather_id = w.id.clone();
        }
        // Reconcile CSP 24h time & WeatherFX controller availability after scanning AC root.
        let (tmin, tmax) = self.time_bounds();
        self.time_seconds = self.time_seconds.clamp(tmin, tmax);
        let (amin, amax) = self.ambient_bounds();
        self.ambient = self.ambient.clamp(amin, amax);
        if c.csp_wfx.wfx_enabled {
            let valid_ctrl = self
                .weather_controller
                .as_deref()
                .is_some_and(|id| c.csp_wfx.controller(id).is_some());
            if !valid_ctrl && (!self.wfx_initialized || self.weather_controller.is_some()) {
                self.weather_controller = Some(c.csp_wfx.base_controller.clone());
                if let Some(wt) = c
                    .weather
                    .iter()
                    .find(|w| w.id == self.weather_id)
                    .and_then(|w| w.weather_type)
                {
                    self.csp_weather_type = wt;
                }
            }
            self.wfx_initialized = true;
        }
        // Drop custom opponents whose car is no longer installed.
        if self.custom_grid {
            self.custom_opponents
                .retain(|o| c.cars.iter().any(|car| car.id == o.car_id));
            if self.custom_opponents.is_empty() {
                self.custom_grid = false;
            }
        }
    }

    fn time_bounds(&self) -> (u32, u32) {
        if self.content.csp_wfx.conditions_24h {
            (race::TIME_MIN_24H, race::TIME_MAX_24H)
        } else {
            (race::TIME_MIN, race::TIME_MAX)
        }
    }

    fn ambient_bounds(&self) -> (i32, i32) {
        if self.content.csp_wfx.extended_limits {
            (-10, 50)
        } else {
            (0, 40)
        }
    }

    fn active_wfx_controller(&self) -> Option<&csp::WeatherController> {
        if !self.content.csp_wfx.wfx_enabled {
            return None;
        }
        let id = self.weather_controller.as_deref()?;
        self.content.csp_wfx.controller(id)
    }

    fn active_weather_temp_coeff(&self) -> f64 {
        if let Some(ctrl) = self.active_wfx_controller() {
            let wtype = if ctrl.follows_weather {
                self.csp_weather_type
            } else {
                15
            };
            content::best_weather_preset(&self.content.weather, wtype).1
        } else {
            self.content
                .weather
                .iter()
                .find(|w| w.id == self.weather_id)
                .map(|w| w.temp_coeff)
                .unwrap_or(1.0)
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let car_q = self.car_filter.read(cx).text().to_lowercase();
        let track_q = self.track_filter.read(cx).text().to_lowercase();
        let matches = |hay: &str, q: &str| q.split_whitespace().all(|w| hay.contains(w));
        // A brand that vanished after a rescan would hide every car.
        if let Some(b) = &self.car_brand
            && !self
                .content
                .car_brands
                .iter()
                .any(|brand| brand.name.to_lowercase() == b.to_lowercase())
        {
            self.car_brand = None;
        }
        let brand = self.car_brand.as_ref().map(|b| b.to_lowercase());
        let cars_view: Vec<_> = (0..self.content.cars.len())
            .filter(|&i| {
                (!self.car_issues_only || !self.content.cars[i].health.is_ok())
                    && brand
                        .as_deref()
                        .is_none_or(|b| self.content.cars[i].brand_name().to_lowercase() == b)
                    && matches(&self.content.car_search[i], &car_q)
            })
            .collect();
        if cars_view != self.cars_view && !cars_view.is_empty() {
            self.car_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.cars_view = cars_view;
        self.tracks_view = (0..self.content.tracks.len())
            .filter(|&i| {
                (!self.track_issues_only || !self.content.tracks[i].layout.health.is_ok())
                    && matches(&self.content.track_search[i], &track_q)
            })
            .collect();
        self.cars_view.sort_by(|&a, &b| {
            self.car_sort.compare(
                &self.content.cars[a],
                &self.content.cars[b],
                self.car_sort_desc,
            )
        });
        self.tracks_view.sort_by(|&a, &b| {
            self.track_sort.compare(
                &self.content.tracks[a],
                &self.content.tracks[b],
                self.track_sort_desc,
            )
        });
        cx.notify();
    }

    pub(crate) fn selected_car(&self) -> Option<&Car> {
        self.car.and_then(|i| self.content.cars.get(i))
    }

    pub(crate) fn selected_track(&self) -> Option<&TrackEntry> {
        self.track.and_then(|i| self.content.tracks.get(i))
    }

    fn quick_drive(&self, cx: &Context<Self>) -> Option<QuickDrive> {
        let car = self.selected_car()?;
        let track = self.selected_track()?;
        let skin_id = car
            .skins
            .get(self.skin)
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let eff_opponents = self.effective_opponent_count();
        let mode = match self.mode {
            ModeKind::Practice => Mode::Practice {
                minutes: self.practice_minutes,
            },
            ModeKind::Hotlap => Mode::Hotlap,
            ModeKind::TrackDay => Mode::TrackDay {
                minutes: self.trackday_minutes,
                opponents: eff_opponents,
                ai_level: self.ai_level,
            },
            ModeKind::Race => Mode::Race {
                laps: self.laps,
                opponents: eff_opponents,
                ai_level: self.ai_level,
                starting_position: self.start_position.clamp(1, eff_opponents + 1),
            },
            ModeKind::RaceWeekend => Mode::RaceWeekend {
                practice_minutes: self.weekend_practice,
                qualifying_minutes: self.weekend_qualifying,
                laps: self.laps,
                opponents: eff_opponents,
                ai_level: self.ai_level,
            },
            ModeKind::Drift => Mode::Drift {
                start: self.drift_start,
            },
            ModeKind::Drag => Mode::Drag {
                matches: self.drag_matches,
                ai_level: self.ai_level,
            },
        };
        let (weather_id, temp_coeff, weather_controller, csp_weather_type) =
            if let Some(ctrl) = self.active_wfx_controller() {
                let wtype = if ctrl.follows_weather {
                    self.csp_weather_type
                } else {
                    15
                };
                let (preset_id, coeff) = content::best_weather_preset(&self.content.weather, wtype);
                (preset_id, coeff, Some(ctrl.id.clone()), Some(wtype))
            } else {
                let coeff = self
                    .content
                    .weather
                    .iter()
                    .find(|w| w.id == self.weather_id)
                    .map(|w| w.temp_coeff)
                    .unwrap_or(1.0);
                (self.weather_id.clone(), coeff, None, None)
            };
        let mut q = QuickDrive {
            car_id: car.id.clone(),
            skin_id: skin_id.clone(),
            track_id: track.track_id.clone(),
            layout_id: track.layout.layout_id.clone(),
            driver_name: self.in_driver.read(cx).text(),
            nationality: self.in_nation.read(cx).text().to_uppercase(),
            mode,
            conditions: Conditions {
                time_seconds: self.time_seconds,
                ambient_c: self.ambient as f64,
                weather_id,
                time_multiplier: self.time_multiplier,
                weather_temp_coeff: temp_coeff,
                csp_24h: self.content.csp_wfx.conditions_24h,
                weather_controller,
                csp_weather_type,
            },
            penalties: self.penalties,
            fixed_setup: false,
            use_mph: false,
            ai_aggression: self.ai_aggression,
            custom_grid: self.custom_grid && !self.custom_opponents.is_empty(),
            opponents: Vec::new(),
        };
        if self.mode.has_ai() {
            if self.custom_grid && !self.custom_opponents.is_empty() {
                let mut list = self.custom_opponents.clone();
                if self.mode == ModeKind::Drag {
                    list.truncate(1);
                }
                q.opponents = list;
            } else {
                let count = if self.mode == ModeKind::Drag {
                    1
                } else {
                    self.opponents
                };
                let skins: Vec<String> = car.skins.iter().map(|s| s.id.clone()).collect();
                q.opponents = race::pick_opponents(&car.id, &skin_id, &skins, count);
            }
        }
        Some(q)
    }

    // ---------- actions ----------

    fn go(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.start_game(cx);
    }

    fn start_game(&mut self, cx: &mut Context<Self>) {
        if self.game_running {
            return;
        }
        let (Some(root), Some(q)) = (self.ac_root.clone(), self.quick_drive(cx)) else {
            return self.set_status("Pick a car and a track first.", true, cx);
        };
        if self.mode.has_ai() {
            if q.opponents.is_empty() {
                return self.set_status("Add at least one AI opponent or switch back to Auto grid.", true, cx);
            }
            if let Some(t) = self.selected_track().and_then(|t| t.layout.pitboxes)
                && q.opponents.len() as u32 + 1 > t
            {
                return self.set_status(
                    format!(
                        "This track has only {t} pit boxes; lower the opponent count (currently {} AI + you).",
                        q.opponents.len()
                    ),
                    true,
                    cx,
                );
            }
        }
        self.settings.last_quick_drive = Some(q.clone());
        if let Err(e) = self.settings.save() {
            return self.set_status(format!("Couldn't save settings: {e:#}"), true, cx);
        }

        if let Err(e) = launch::write_race_ini(&root, &q) {
            return self.set_status(format!("Couldn't write race.ini: {e:#}"), true, cx);
        }
        let opts = launch::LaunchOptions {
            proton: self.settings.proton.clone(),
            input: self.settings.proton_input.clone(),
        };
        let prev_result_mtime = ac_core::results::race_out_mtime(&root);
        let began = std::time::SystemTime::now();
        match launch::start(&root, &opts) {
            Ok(mut child) => {
                self.game_running = true;
                if let Some(events) = &self.events { events.update(cx, |view, cx| view.set_running(true, cx)); }
                if let Some(online) = &self.online { online.update(cx, |view, cx| view.set_running(true, cx)); }
                if let Some(replays) = &self.replays_view { replays.update(cx, |view, cx| view.set_running(true, cx)); }
                let car_name = self.selected_car().map(|c| c.name.as_str()).unwrap_or(&q.car_id);
                let track_name = self.selected_track().map(|t| t.layout.name.as_str()).unwrap_or(&q.track_id);
                let mode_name = self.mode.label();
                self.discord.set(Some(ac_core::discord::Presence::playing(
                    car_name.to_owned(),
                    format!("{track_name} · {mode_name}"),
                )));
                self.set_status("Assetto Corsa is starting…", false, cx);
                cx.spawn(async move |this, cx| {
                    let (code, captured) = cx
                        .background_executor()
                        .spawn(async move {
                            let code = child.wait();
                            let captured = match &code {
                                Ok(c) if c.success() => ac_core::results::capture_if_new(
                                    &root,
                                    prev_result_mtime,
                                    began,
                                    "quick_drive",
                                ),
                                _ => Ok(None),
                            };
                            (code, captured)
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        this.game_running = false;
                        if let Some(events) = &this.events { events.update(cx, |view, cx| view.set_running(false, cx)); }
                        if let Some(online) = &this.online { online.update(cx, |view, cx| view.set_running(false, cx)); }
                        if let Some(replays) = &this.replays_view { replays.update(cx, |view, cx| view.refresh(cx)); replays.update(cx, |view, cx| view.set_running(false, cx)); }
                        this.discord.set(Some(ac_core::discord::Presence::idle()));
                        match code {
                            Ok(c) if c.success() => {
                                let msg = match captured {
                                    Ok(Some((entry, true))) => match entry.best_lap_ms {
                                        Some(ms) => format!("Game closed. New PB: {}!", ac_core::results::format_lap_ms(ms)),
                                        None => "Game closed. Result saved.".into(),
                                    },
                                    Ok(Some(_)) => "Game closed. Result saved.".into(),
                                    _ => "Game closed.".into(),
                                };
                                this.set_status(msg, false, cx);
                            }
                            Ok(c) => this.set_status(
                                format!("Game exited with {c}. Is Steam running?"),
                                true,
                                cx,
                            ),
                            Err(e) => {
                                this.set_status(format!("Lost track of the game: {e}"), true, cx)
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
            Err(e) => self.set_status(format!("{e:#}"), true, cx),
        }
    }

    fn save_settings(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let root_text = self.in_root.read(cx).text();
        let root = PathBuf::from(root_text.trim());
        if !paths::is_ac_root(&root) {
            return self.set_status(
                "That folder doesn't contain acs.exe and content/cars.",
                true,
                cx,
            );
        }
        let proton = self.in_proton.read(cx).text();
        let discord_app_id = self.in_discord_app_id.read(cx).text().trim().to_owned();
        self.settings.ac_root = Some(root.clone());
        self.settings.driver_name = self.in_driver.read(cx).text();
        self.settings.nationality = self.in_nation.read(cx).text().to_uppercase();
        self.settings.proton = (!proton.trim().is_empty()).then(|| PathBuf::from(proton.trim()));
        self.settings.discord_app_id = discord_app_id.clone();
        if let Err(e) = self.settings.save() {
            return self.set_status(format!("Couldn't save settings: {e:#}"), true, cx);
        }
        self.discord.configure(self.settings.discord_rpc, discord_app_id);
        let changed = self.ac_root.as_ref() != Some(&root);
        self.ac_root = Some(root);
        if changed {
            self.game_cfg = None;
            self.mods_view = None;
            self.apps_view = None;
            self.csp_view = None;
            self.online = None;
            self.replays_view = None;
            self.setups_view = None;
            self.doctor_report = None;
            self.csp_rollback_confirm = None;
            self.csp_clear_backups_confirm = false;
        }
        self.set_status("Settings saved.", false, cx);
        if changed {
            self.reload(cx);
            self.refresh_doctor_state(cx);
        }
    }

    fn refresh_download_usage(&mut self, cx: &mut Context<Self>) {
        self.run_download_maintenance(false, cx);
    }

    fn run_download_maintenance(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.download_working || (clear && self.busy) {
            return;
        }
        let path = download_base_dir(self.settings.download_dir.as_deref());
        if clear && self.clear_download_confirm.as_ref() != Some(&path) {
            return;
        }
        self.clear_download_confirm = None;
        if clear {
            self.install_generation = self.install_generation.wrapping_add(1);
            self.install = None;
        }
        self.download_working = true;
        self.download_clearing = clear;
        self.download_usage = if clear {
            "Clearing archives…"
        } else {
            "Measuring archives…"
        }
        .into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                let removed = if clear { Some(manage_archives(&path, true)?) } else { None };
                let remaining = manage_archives(&path, false)?;
                Ok::<_, std::io::Error>((removed, remaining))
            }).await;
            this.update(cx, |this, cx| {
                this.download_working = false;
                this.download_clearing = false;
                match result {
                    Ok((removed, (count, bytes))) => {
                        this.download_usage = format!("{count} archives · {}", crate::browser_view::format_bytes(bytes as i64));
                        if let Some((count, bytes)) = removed {
                            // A preview of a removed archive is no longer installable.
                            this.install = None;
                            this.set_status(format!("Cleared {count} archives ({}). Installed mods were not touched.", crate::browser_view::format_bytes(bytes as i64)), false, cx);
                        }
                    }
                    Err(error) => {
                        this.download_usage = format!("Could not read download storage: {error}");
                        if clear {
                            this.set_status(format!("Could not finish clearing archives: {error}. Some files may already have been removed."), true, cx);
                        }
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    fn save_download_directory(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.download_working {
            return;
        }
        let text = self.in_download_dir.read(cx).text();
        let path = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
        if let Some(path) = &path {
            if !path.is_absolute() {
                return self.set_status(
                    "Choose an absolute download directory, or leave it empty for the default.",
                    true,
                    cx,
                );
            }
            if let Err(error) =
                std::fs::create_dir_all(path).and_then(|_| std::fs::read_dir(path).map(|_| ()))
            {
                return self.set_status(
                    format!("Cannot use download directory: {error}"),
                    true,
                    cx,
                );
            }
        }
        let mut settings = self.settings.clone();
        settings.download_dir = path;
        if let Err(error) = settings.save() {
            return self.set_status(
                format!("Couldn't save download directory: {error:#}"),
                true,
                cx,
            );
        }
        self.settings = settings;
        self.clear_download_confirm = None;
        self.set_status("Download directory saved. New downloads use it immediately; existing files have not been moved.", false, cx);
        self.refresh_download_usage(cx);
    }

    fn refresh_doctor_state(&mut self, cx: &mut Context<Self>) {
        if self.csp_manifest.is_none() {
            self.csp_manifest = csp_releases::load_cached_manifest();
        }
        let root = self.ac_root.clone();
        cx.spawn(async move |this, cx| {
            let (installed, backups, cached) = cx
                .background_executor()
                .spawn(async move {
                    let cached = csp_releases::list_cached_versions();
                    let Some(root) = root else {
                        return (None, Vec::new(), cached);
                    };
                    let installed = csp::installed_version(&root)
                        .map(|v| (v, csp::installed_build(&root)));
                    let backups = doctor::list_csp_backups(&root);
                    (installed, backups, cached)
                })
                .await;
            this.update(cx, |this, cx| {
                this.csp_installed = installed;
                this.csp_backups = backups;
                this.csp_cached_versions = cached;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_doctor(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.start_doctor_check(cx);
    }

    fn start_doctor_check(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            self.set_status("Set your Assetto Corsa folder first.", true, cx);
            return;
        };
        if self.doctor_busy {
            return;
        }
        self.doctor_busy = true;
        self.csp_activity = Some(CspActivity::Message("Running Proton & CSP checks…".into()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (report, backups) = cx
                .background_executor()
                .spawn(async move {
                    let report = doctor::run(&root);
                    let backups = doctor::list_csp_backups(&root);
                    (report, backups)
                })
                .await;
            this.update(cx, |this, cx| {
                this.doctor_busy = false;
                this.csp_activity = None;
                let summary = report.summary();
                let is_err = report.counts().2 > 0;
                this.csp_installed = report
                    .csp_version
                    .clone()
                    .map(|v| (v, report.csp_build));
                this.doctor_report = Some(report);
                this.csp_backups = backups;
                this.set_status(format!("Doctor: {summary}"), is_err, cx);
            })
            .ok();
        })
        .detach();
    }

    fn fetch_csp_manifest(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.csp_manifest_busy {
            return;
        }
        self.csp_manifest_busy = true;
        self.csp_manifest_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let manifest = csp_releases::fetch_manifest()?;
                    let cached = csp_releases::list_cached_versions();
                    Ok::<_, anyhow::Error>((manifest, cached))
                })
                .await;
            this.update(cx, |this, cx| {
                this.csp_manifest_busy = false;
                match res {
                    Ok((manifest, cached)) => {
                        let count = manifest.releases.len();
                        let rec = manifest
                            .recommended_version
                            .as_deref()
                            .map(|v| format!("recommended v{v}"))
                            .unwrap_or_default();
                        let lat = manifest
                            .latest_version
                            .as_deref()
                            .map(|v| format!("latest v{v}"))
                            .unwrap_or_default();
                        let summary = match (rec.is_empty(), lat.is_empty()) {
                            (false, false) => format!(" ({rec}, {lat})"),
                            (false, true) => format!(" ({rec})"),
                            (true, false) => format!(" ({lat})"),
                            (true, true) => String::new(),
                        };
                        this.csp_manifest = Some(manifest);
                        this.csp_cached_versions = cached;
                        this.csp_manifest_error = None;
                        this.set_status(
                            format!("Fetched {count} official CSP releases{summary}."),
                            false,
                            cx,
                        );
                    }
                    Err(e) => {
                        let msg = format!("{e:#}");
                        this.csp_manifest_error = Some(msg.clone());
                        this.set_status(format!("CSP manifest fetch failed: {msg}"), true, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_csp_release_notes(&mut self, version: String, cx: &mut Context<Self>) {
        if self.csp_expanded_info.as_deref() == Some(version.as_str()) {
            self.csp_expanded_info = None;
            cx.notify();
            return;
        }
        self.csp_expanded_info = Some(version.clone());
        if self.csp_info_cache.contains_key(&version) {
            cx.notify();
            return;
        }
        self.csp_info_loading = Some(version.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ver_bg = version.clone();
            let res = cx
                .background_executor()
                .spawn(async move { csp_releases::fetch_release_info(&ver_bg) })
                .await;
            this.update(cx, |this, cx| {
                if this.csp_info_loading.as_deref() == Some(version.as_str()) {
                    this.csp_info_loading = None;
                }
                match res {
                    Ok(info) => {
                        this.csp_info_cache.insert(version, info);
                        cx.notify();
                    }
                    Err(e) => {
                        this.set_status(
                            format!("Couldn't load notes for CSP v{version}: {e:#}"),
                            true,
                            cx,
                        );
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn install_csp_version(
        &mut self,
        version: String,
        expected_size: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.ac_root.clone() else {
            self.set_status("Set your Assetto Corsa folder first.", true, cx);
            return;
        };
        if self.doctor_busy || self.busy {
            return;
        }
        self.doctor_busy = true;
        self.csp_rollback_confirm = None;
        self.csp_clear_backups_confirm = false;
        self.csp_activity = Some(CspActivity::Downloading {
            version: version.clone(),
            downloaded: 0,
            total: expected_size,
        });
        self.set_status(format!("Preparing CSP v{version}…"), false, cx);

        let progress = Arc::new(CspProgressShared::new(expected_size));
        let progress_poll = progress.clone();
        let ver_poll = version.clone();
        self.csp_progress_task = Some(cx.spawn(async move |this, cx| {
            let mut last_dl = u64::MAX;
            let mut last_stage = u8::MAX;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if progress_poll.done.load(Ordering::Relaxed) {
                    break;
                }
                let stage = progress_poll.stage.load(Ordering::Relaxed);
                let dl = progress_poll.downloaded.load(Ordering::Relaxed);
                let total_raw = progress_poll.total.load(Ordering::Relaxed);
                let total = (total_raw > 0).then_some(total_raw);
                if dl == last_dl && stage == last_stage {
                    continue;
                }
                last_dl = dl;
                last_stage = stage;
                let activity = match stage {
                    0 => CspActivity::Downloading {
                        version: ver_poll.clone(),
                        downloaded: dl,
                        total,
                    },
                    1 => CspActivity::Message(format!(
                        "Backing up current CSP and installing v{ver_poll}…"
                    )),
                    _ => CspActivity::Message(format!(
                        "Verifying CSP v{ver_poll} installation…"
                    )),
                };
                if this
                    .update(cx, |this, cx| {
                        this.csp_activity = Some(activity);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));

        let progress_bg = progress.clone();
        let ver_bg = version.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (archive, from_cache) = csp_releases::download_release(
                        &ver_bg,
                        expected_size,
                        |p| {
                            progress_bg.downloaded.store(p.downloaded, Ordering::Relaxed);
                            if let Some(t) = p.total {
                                progress_bg.total.store(t, Ordering::Relaxed);
                            }
                        },
                    )?;
                    progress_bg.stage.store(1, Ordering::Relaxed);
                    let mut outcome = doctor::install_csp_archive_with_backup(
                        &archive,
                        &root,
                        &format!("online:{ver_bg}"),
                    )?;
                    outcome.from_cache = from_cache;
                    progress_bg.stage.store(2, Ordering::Relaxed);
                    let report = doctor::run(&root);
                    let backups = doctor::list_csp_backups(&root);
                    let cached = csp_releases::list_cached_versions();
                    Ok::<_, anyhow::Error>((outcome, report, backups, cached))
                })
                .await;
            progress.done.store(true, Ordering::Relaxed);
            this.update(cx, |this, cx| {
                this.csp_progress_task = None;
                this.doctor_busy = false;
                this.csp_activity = None;
                match res {
                    Ok((outcome, report, backups, cached)) => {
                        let ver = outcome
                            .installed_version
                            .as_deref()
                            .or(report.csp_version.as_deref())
                            .map(|v| match outcome.installed_build.or(report.csp_build) {
                                Some(b) => format!("CSP {v} (b{b})"),
                                None => format!("CSP {v}"),
                            })
                            .unwrap_or_else(|| format!("CSP {version}"));
                        this.csp_installed = report
                            .csp_version
                            .clone()
                            .map(|v| (v, report.csp_build));
                        this.doctor_report = Some(report);
                        this.csp_backups = backups;
                        this.csp_cached_versions = cached;
                        this.csp_view = None;
                        let cache_note = if outcome.from_cache { " from cache" } else { "" };
                        let removed_note = if outcome.files_removed > 0 {
                            format!(", {} old removed", outcome.files_removed)
                        } else {
                            String::new()
                        };
                        this.set_status(
                            format!(
                                "Installed {ver}{cache_note} ({} files{removed_note}, rollback backup saved).",
                                outcome.files_copied
                            ),
                            false,
                            cx,
                        );
                    }
                    Err(e) => {
                        this.set_status(
                            format!("CSP v{version} install failed: {e:#}"),
                            true,
                            cx,
                        );
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn rollback_csp_snapshot(&mut self, snapshot_id: String, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            self.set_status("Set your Assetto Corsa folder first.", true, cx);
            return;
        };
        if self.doctor_busy || self.busy {
            return;
        }
        self.doctor_busy = true;
        self.csp_rollback_confirm = None;
        self.csp_clear_backups_confirm = false;
        self.csp_activity = Some(CspActivity::Message("Rolling back CSP…".into()));
        self.set_status("Rolling back CSP…", false, cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let outcome = doctor::rollback_csp(&root, &snapshot_id)?;
                    let report = doctor::run(&root);
                    let backups = doctor::list_csp_backups(&root);
                    Ok::<_, anyhow::Error>((outcome, report, backups))
                })
                .await;
            this.update(cx, |this, cx| {
                this.doctor_busy = false;
                this.csp_activity = None;
                match res {
                    Ok((outcome, report, backups)) => {
                        let target = match (&outcome.restored_version, outcome.restored_build) {
                            (Some(v), Some(b)) => format!("CSP {v} (b{b})"),
                            (Some(v), None) => format!("CSP {v}"),
                            (None, _) => "no CSP installed".into(),
                        };
                        this.csp_installed = report
                            .csp_version
                            .clone()
                            .map(|v| (v, report.csp_build));
                        this.doctor_report = Some(report);
                        this.csp_backups = backups;
                        this.csp_view = None;
                        this.set_status(
                            format!(
                                "Rolled back to {target} ({} restored, {} removed).",
                                outcome.files_restored, outcome.files_removed
                            ),
                            false,
                            cx,
                        );
                    }
                    Err(e) => {
                        this.set_status(format!("CSP rollback failed: {e:#}"), true, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn clear_csp_backups(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            return;
        };
        if self.doctor_busy || self.busy {
            return;
        }
        self.doctor_busy = true;
        self.csp_clear_backups_confirm = false;
        self.csp_rollback_confirm = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let cleared = doctor::clear_csp_backups(&root)?;
                    let backups = doctor::list_csp_backups(&root);
                    Ok::<_, anyhow::Error>((cleared, backups))
                })
                .await;
            this.update(cx, |this, cx| {
                this.doctor_busy = false;
                match res {
                    Ok(((count, freed), backups)) => {
                        this.csp_backups = backups;
                        this.set_status(
                            format!(
                                "Removed {count} CSP rollback backup{} ({}).",
                                if count == 1 { "" } else { "s" },
                                fmt_bytes(freed)
                            ),
                            false,
                            cx,
                        );
                    }
                    Err(e) => {
                        this.set_status(format!("Couldn't clear CSP backups: {e:#}"), true, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn install_doctor_fonts(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            self.set_status("Set your Assetto Corsa folder first.", true, cx);
            return;
        };
        if self.doctor_busy {
            return;
        }
        self.doctor_busy = true;
        self.csp_activity = Some(CspActivity::Message("Copying AC fonts into Proton prefix…".into()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let copied = doctor::install_bundled_fonts(&root)?;
                    let report = doctor::run(&root);
                    Ok::<_, anyhow::Error>((copied, report))
                })
                .await;
            this.update(cx, |this, cx| {
                this.doctor_busy = false;
                this.csp_activity = None;
                match res {
                    Ok((copied, report)) => {
                        this.doctor_report = Some(report);
                        let msg = if copied == 0 {
                            "No missing AC fonts to copy.".into()
                        } else {
                            format!(
                                "Copied {copied} font file{} into the Proton prefix.",
                                if copied == 1 { "" } else { "s" }
                            )
                        };
                        this.set_status(msg, false, cx);
                    }
                    Err(e) => this.set_status(format!("Font install failed: {e:#}"), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn install_csp_from_archive(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            self.set_status("Set your Assetto Corsa folder first.", true, cx);
            return;
        };
        if self.doctor_busy || self.busy {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select CSP archive (.zip or .7z)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(archive) = paths.into_iter().next() else {
                return;
            };
            let fname = archive
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            this.update(cx, |this, cx| {
                this.doctor_busy = true;
                this.csp_rollback_confirm = None;
                this.csp_clear_backups_confirm = false;
                this.csp_activity = Some(CspActivity::Message(format!(
                    "Backing up current CSP and installing {fname}…"
                )));
                this.set_status(format!("Installing CSP from {fname}…"), false, cx);
            })
            .ok();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let source = format!("archive:{fname}");
                    let outcome = doctor::install_csp_archive_with_backup(&archive, &root, &source)?;
                    let report = doctor::run(&root);
                    let backups = doctor::list_csp_backups(&root);
                    Ok::<_, anyhow::Error>((outcome, report, backups))
                })
                .await;
            this.update(cx, |this, cx| {
                this.doctor_busy = false;
                this.csp_activity = None;
                match res {
                    Ok((outcome, report, backups)) => {
                        let ver = outcome
                            .installed_version
                            .as_deref()
                            .or(report.csp_version.as_deref())
                            .map(|v| match outcome.installed_build.or(report.csp_build) {
                                Some(b) => format!("CSP {v} (b{b})"),
                                None => format!("CSP {v}"),
                            })
                            .unwrap_or_else(|| "CSP".into());
                        this.csp_installed = report
                            .csp_version
                            .clone()
                            .map(|v| (v, report.csp_build));
                        this.doctor_report = Some(report);
                        this.csp_backups = backups;
                        this.csp_view = None;
                        this.set_status(
                            format!(
                                "Installed {ver} ({} files, rollback backup saved).",
                                outcome.files_copied
                            ),
                            false,
                            cx,
                        );
                    }
                    Err(e) => this.set_status(format!("CSP install failed: {e:#}"), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_csp_page(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = mods::open_url(doctor::CSP_PATCH_URL) {
            self.set_status(format!("Couldn't open CSP page: {e:#}"), true, cx);
        }
    }

    fn browse_download_directory(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select browser download directory".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| {
                    this.in_download_dir.update(cx, |input, cx| {
                        input.set_text(path.display().to_string(), cx)
                    });
                    this.clear_download_confirm = None;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn browse_root(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Assetto Corsa folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| {
                    this.in_root
                        .update(cx, |i, cx| i.set_text(p.display().to_string(), cx));
                })
                .ok();
            }
        })
        .detach();
    }

    fn detect_root(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        match paths::find_ac_root() {
            Some(p) => {
                self.in_root
                    .update(cx, |i, cx| i.set_text(p.display().to_string(), cx));
                self.set_status(format!("Found {}", p.display()), false, cx);
            }
            None => self.set_status(
                "Couldn't find Assetto Corsa in any Steam library.",
                true,
                cx,
            ),
        }
    }

    fn ensure_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.is_some() {
            return;
        }
        let browser = cx.new(|cx| BrowserView::new(window, cx));
        cx.subscribe(&browser, |this, _, event: &PreviewDownload, cx| {
            if this.busy {
                this.set_status("Wait for the current installation to finish.", true, cx);
                return;
            }
            this.preview_archive(event.0.clone(), cx);
        })
        .detach();
        cx.subscribe_in(&browser, window, |this, _, event: &SwitchSubTab, window, cx| {
            this.switch_sub_tab(event.0, window, cx);
        })
        .detach();
        self.browser = Some(browser);
    }

    fn preview_archive(&mut self, archive: PathBuf, cx: &mut Context<Self>) {
        if self.download_clearing {
            return self.set_status("Wait for download storage maintenance to finish.", true, cx);
        }
        let Some(root) = self.ac_root.clone() else {
            self.set_status(
                "Set your Assetto Corsa folder in Settings before installing mods.",
                true,
                cx,
            );
            return;
        };
        if self.busy {
            return;
        }
        if let Some(browser) = &self.browser {
            browser.update(cx, |browser, cx| browser.set_active(false, cx));
        }
        self.install_generation = self.install_generation.wrapping_add(1);
        let generation = self.install_generation;
        self.install = None;
        self.page = Page::Install;
        self.set_status("Inspecting archive…", false, cx);
        cx.spawn(async move |this, cx| {
            let a = archive.clone();
            let planned_root = root.clone();
            let plan = cx
                .background_executor()
                .spawn(async move { install::plan(&a, &planned_root) })
                .await;
            this.update(cx, |this, cx| {
                if this.install_generation != generation
                    || this.ac_root.as_ref() != Some(&root)
                    || this.busy
                {
                    return;
                }
                match plan {
                    Ok(items) => {
                        this.install = Some(InstallState {
                            root: root.clone(),
                            archive,
                            items,
                        });
                        this.status = None;
                        cx.notify();
                    }
                    Err(e) => this.set_status(format!("{e:#}"), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn on_drop_files(
        &mut self,
        paths: &ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ac_root.is_none() {
            self.page = Page::Install;
            return self.set_status(
                "Set your Assetto Corsa folder in Settings before installing mods.",
                true,
                cx,
            );
        }
        if self.busy {
            return self.set_status("Wait for the current install to finish.", true, cx);
        }
        let mut dropped_files = Vec::new();
        let mut saw_dir = false;
        for path in paths.paths() {
            if path.is_file() {
                dropped_files.push(path.clone());
            } else if path.is_dir() {
                saw_dir = true;
            }
        }
        if dropped_files.is_empty() {
            self.page = Page::Install;
            let msg = if saw_dir {
                "Drop a .zip, .7z, .rar archive or PP filter .ini file (folders are not supported)."
            } else {
                "No readable mod file found in the dropped items."
            };
            return self.set_status(msg, true, cx);
        }
        self.picker = None;
        self.grid_editor_open = false;
        self.support_open = false;
        self.weather_menu = None;
        self.wfx_ctrl_menu = None;
        let first = dropped_files.remove(0);
        for extra in dropped_files {
            self.install_queue.push_back(extra);
        }
        self.preview_archive(first, cx);
    }

    fn preview_next_queued(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.install_queue.pop_front() {
            self.preview_archive(next, cx);
        }
    }

    fn choose_archive(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.ac_root.is_none() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select mod archive (.zip, .7z, .rar) or PP filter (.ini)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let mut iter = paths.into_iter();
            let Some(first) = iter.next() else {
                return;
            };
            let rest: Vec<PathBuf> = iter.collect();
            this.update(cx, |this, cx| {
                for extra in rest {
                    this.install_queue.push_back(extra);
                }
                this.preview_archive(first, cx);
            })
            .ok();
        })
        .detach();
    }

    fn do_install(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.download_clearing {
            return self.set_status("Wait for download storage maintenance to finish.", true, cx);
        }
        if self.busy {
            return;
        }
        let Some(state) = self.install.as_ref() else {
            return;
        };
        if state.items.iter().any(|i| i.needs_car) {
            return self.set_status(
                "Choose a target car for every skin or sound mod before installing.",
                true,
                cx,
            );
        }
        let Some(state) = self.install.take() else {
            return;
        };
        if self.ac_root.as_ref() != Some(&state.root) {
            self.set_status(
                "Game folder changed. Preview the archive again before installing.",
                true,
                cx,
            );
            return;
        }
        let has_python_app = state
            .items
            .iter()
            .any(|i| i.kind == install::Kind::PythonApp);
        let has_app = state.items.iter().any(|i| {
            matches!(
                i.kind,
                install::Kind::PythonApp | install::Kind::LuaApp | install::Kind::Weather
            )
        });
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let InstallState { root, archive, items } = state;
            let n = items.len();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let files = install::install(&archive, &items)?;
                    let manifest_warn = ac_core::mods::record_install(&root, &archive, &items).err();
                    Ok::<_, anyhow::Error>((files, manifest_warn))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((files, manifest_warn)) => {
                        let items_label = if n == 1 {
                            "1 item".to_string()
                        } else {
                            format!("{n} items")
                        };
                        let files_label = if files == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{files} files")
                        };
                        let py_hint = if has_python_app {
                            " Enable Python apps in Mods > Apps."
                        } else {
                            ""
                        };
                        let msg = if let Some(err) = manifest_warn {
                            format!(
                                "Installed {items_label}, {files_label} (manifest warning: {err:#}).{py_hint}"
                            )
                        } else {
                            format!("Installed {items_label}, {files_label}.{py_hint}")
                        };
                        this.set_status(msg, false, cx);
                        if let Some(mods_view) = &this.mods_view {
                            mods_view.update(cx, |view, cx| view.refresh(cx));
                        }
                        if has_app
                            && let Some(apps_view) = &this.apps_view
                        {
                            apps_view.update(cx, |view, cx| view.refresh(cx));
                        }
                        this.reload(cx);
                        this.preview_next_queued(cx);
                    }
                    Err(e) => this.set_status(format!("Install failed: {e:#}"), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn unpack_acd(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(car) = self.selected_car() else {
            return;
        };
        let out = car.dir.join("data");
        if out.exists() {
            return self.set_status(
                "This car already has a data folder; not overwriting it.",
                true,
                cx,
            );
        }
        match acd::unpack(&car.dir.join("data.acd"), &out) {
            Ok(n) => self.set_status(
                format!("Unpacked {n} files to {}", out.display()),
                false,
                cx,
            ),
            Err(e) => self.set_status(format!("Unpack failed: {e:#}"), true, cx),
        }
    }

    fn pack_acd(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(car) = self.selected_car() else {
            return;
        };
        let acd_path = car.dir.join("data.acd");
        if acd_path.exists() {
            let backup = car.dir.join("data.acd~cm-rs-backup");
            if let Err(e) = std::fs::copy(&acd_path, &backup) {
                return self.set_status(format!("Couldn't back up data.acd: {e}"), true, cx);
            }
        }
        match acd::pack(&car.dir.join("data"), &acd_path) {
            Ok(n) => self.set_status(
                format!("Packed {n} files into data.acd (old one kept as data.acd~cm-rs-backup)"),
                false,
                cx,
            ),
            Err(e) => self.set_status(format!("Pack failed: {e:#}"), true, cx),
        }
    }

    // ---------- game settings ----------

    /// Loads the cfg files the first time the page opens (and after the AC folder changes).
    fn open_game_page(&mut self, cx: &mut Context<Self>) {
        if self.game_cfg.is_some() {
            return;
        }
        let Some(root) = self.ac_root.clone() else {
            self.game_error = Some("Set the Assetto Corsa folder in Settings first.".into());
            return;
        };
        match GameConfig::load(&root) {
            Ok(c) => {
                self.game_cfg = Some(c);
                self.game_error = None;
            }
            Err(e) => self.game_error = Some(format!("{e:#}")),
        }
        cx.notify();
    }

    fn save_game(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.game_cfg.as_mut() else {
            return;
        };
        match c.save() {
            Ok(files) if files.is_empty() => self.set_status("Nothing to save.", false, cx),
            Ok(files) => {
                let note = if self.game_running {
                    " Restart the game to apply."
                } else {
                    ""
                };
                self.set_status(format!("Saved {}.{note}", files.join(", ")), false, cx)
            }
            Err(e) => self.set_status(format!("Couldn't save game settings: {e:#}"), true, cx),
        }
    }

    fn revert_game(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.game_cfg = None;
        self.capturing = None;
        self.open_game_page(cx);
        self.set_status("Reverted to the saved game settings.", false, cx);
    }

    fn assign_key(&mut self, vk: Option<u32>, cx: &mut Context<Self>) {
        let (Some(i), Some(c)) = (self.capturing.take(), self.game_cfg.as_mut()) else {
            return;
        };
        let bind = &game_cfg::BINDS[i];
        c.set_bind(bind, vk);
        let conflicts = c.conflicts(bind);
        if !conflicts.is_empty() {
            self.status = Some((
                format!(
                    "{} shares its key with {}.",
                    bind.label,
                    conflicts.join(", ")
                ),
                true,
            ));
        }
        cx.notify();
    }

    fn capture_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.capturing.is_none() {
            return;
        }
        cx.stop_propagation();
        if e.keystroke.key == "escape" {
            self.capturing = None;
            return cx.notify();
        }
        match game_cfg::vk_from_key(&e.keystroke.key) {
            Some(vk) => self.assign_key(Some(vk), cx),
            None => self.set_status(
                format!("AC can't bind “{}”; try another key.", e.keystroke.key),
                true,
                cx,
            ),
        }
    }

    /// Modifier keys arrive as modifier changes, not key presses. AC wants the
    /// left/right variant; GPUI doesn't say which side, so the left one is used.
    fn capture_modifier(
        &mut self,
        e: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.capturing.is_none() {
            return;
        }
        let m = e.modifiers;
        let vk = if m.control {
            0xA2
        } else if m.shift {
            0xA0
        } else if m.alt {
            0xA4
        } else {
            return;
        };
        self.assign_key(Some(vk), cx);
    }

    fn game_control(
        &self,
        idx: usize,
        s: &Setting,
        c: &GameConfig,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let value = c.get(s.file, s.section, s.key).unwrap_or("").to_owned();
        let base = idx * 100;
        fn set(
            idx: usize,
            v: String,
            cx: &mut Context<CmApp>,
        ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
            cx.listener(move |this, _, _, cx| {
                let s = &this.game_settings[idx];
                let (file, section, key) = (s.file, s.section, s.key);
                if let Some(c) = this.game_cfg.as_mut() {
                    c.set(file, section, key, &v);
                }
                cx.notify();
            })
        }
        match &s.kind {
            Kind::Toggle => {
                let on = value.trim() != "0" && !value.is_empty();
                segmented(vec![
                    chip(("gs", base), "On", on).on_click(set(idx, "1".into(), cx)),
                    chip(("gs", base + 1), "Off", !on).on_click(set(idx, "0".into(), cx)),
                ])
                .into_any_element()
            }
            Kind::Choice(opts) => {
                let known = opts.iter().any(|(v, _)| *v == value);
                let items: Vec<_> = opts
                    .iter()
                    .enumerate()
                    .map(|(j, (v, label))| {
                        chip(("gs", base + j), *label, *v == value).on_click(set(
                            idx,
                            (*v).to_owned(),
                            cx,
                        ))
                    })
                    .collect();
                let control = if opts.len() <= 6 {
                    segmented(items)
                } else {
                    div().flex().flex_wrap().items_center().gap_1().children(items)
                };
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(control)
                    .when(!known && !value.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .child(format!("current: {value}")),
                        )
                    })
                    .into_any_element()
            }
            Kind::Filter => {
                div()
                    .flex()
                    .flex_1()
                    .flex_wrap()
                    .gap_1()
                    .children(c.filters.iter().enumerate().map(|(j, f)| {
                        chip(("gs", base + j), f.clone(), f.eq_ignore_ascii_case(&value))
                            .on_click(set(idx, f.clone(), cx))
                    }))
                    .into_any_element()
            }
            Kind::Number { scale, suffix, .. } => {
                let shown = format!("{}{suffix}", game_cfg::fmt_number(c.number(s) * scale));
                fn step(
                    idx: usize,
                    d: i32,
                    cx: &mut Context<CmApp>,
                ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
                    cx.listener(move |this, _, _, cx| {
                        let s = this.game_settings[idx].clone();
                        if let Some(c) = this.game_cfg.as_mut() {
                            c.step(&s, d);
                        }
                        cx.notify();
                    })
                }
                div()
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::input_bg())
                    .border_1()
                    .border_color(theme::border_strong())
                    .child(
                        div()
                            .id(("gs", base))
                            .role(gpui::Role::Button)
                            .aria_label("Decrease")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::raised()))
                            .child(icons::icon(icons::MINUS, 13.).text_color(theme::text()))
                            .on_click(step(idx, -1, cx)),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(theme::divider()))
                    .child(
                        div()
                            .w(px(96.))
                            .text_center()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(shown),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(theme::divider()))
                    .child(
                        div()
                            .id(("gs", base + 1))
                            .role(gpui::Role::Button)
                            .aria_label("Increase")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::raised()))
                            .child(icons::icon(icons::PLUS, 13.).text_color(theme::text()))
                            .on_click(step(idx, 1, cx)),
                    )
                    .into_any_element()
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn start_pad_capture(&mut self, i: usize, cx: &mut Context<Self>) {
        use ac_core::gamepad::{Press, Reader};
        self.capturing = None;
        let mut reader = match Reader::open() {
            Ok(r) => r,
            Err(e) => return self.set_status(format!("{e:#}"), true, cx),
        };
        self.pad_capturing = Some(i);
        self.status = Some((format!("Listening on {}…", reader.names.join(", ")), false));
        cx.notify();
        self.pad_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..(15_000 / 16) {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                let Some(press) = reader.poll() else { continue };
                let done = this
                    .update(cx, |this, cx| {
                        if this.pad_capturing != Some(i) {
                            return true;
                        }
                        match press {
                            Press::Button(name) => {
                                this.pad_capturing = None;
                                this.pad_mute_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(400));
                                let b = &game_cfg::BINDS[i];
                                if let Some(c) = this.game_cfg.as_mut() {
                                    c.set_pad(b, Some(name));
                                    let others = c.pad_conflicts(b);
                                    this.status = Some(if others.is_empty() {
                                        (format!("{} → {}", b.label, game_cfg::pad_label(name)), false)
                                    } else {
                                        (format!("{} shares {} with {}.", b.label, game_cfg::pad_label(name), others.join(", ")), true)
                                    });
                                }
                                cx.notify();
                                true
                            }
                            Press::Unbindable(_) => {
                                this.set_status("AC can't bind that button (L2/R2 are brake/throttle). Try another.", true, cx);
                                false
                            }
                        }
                    })
                    .unwrap_or(true);
                if done {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                if this.pad_capturing == Some(i) {
                    this.pad_capturing = None;
                    this.set_status("No button pressed.", true, cx);
                }
            })
            .ok();
        }));
    }

    #[cfg(not(target_os = "linux"))]
    fn start_pad_capture(&mut self, _: usize, cx: &mut Context<Self>) {
        self.set_status("Controller capture is Linux-only for now.", true, cx);
    }

    fn keybinds(&self, c: &GameConfig, cx: &mut Context<Self>) -> Vec<Div> {
        let mut panels: Vec<Div> = Vec::new();
        let mut i = 0;
        while i < game_cfg::BINDS.len() {
            let group = game_cfg::BINDS[i].group;
            let start = i;
            while i < game_cfg::BINDS.len() && game_cfg::BINDS[i].group == group {
                i += 1;
            }
            let mut card = group_card().child(group_header(group, None));
            for idx in start..i {
                let b = &game_cfg::BINDS[idx];
                let divided = idx + 1 < i;
                let capturing = self.capturing == Some(idx);
                let bound = c.bind(b);
                let label = if capturing {
                    "Press a key… (Esc cancels)".to_string()
                } else {
                    bound.map(game_cfg::vk_name).unwrap_or_else(|| "—".into())
                };
                let mut conflicts = c.conflicts(b);
                conflicts.extend(c.pad_conflicts(b));
                let pad_capturing = self.pad_capturing == Some(idx);
                let pad = c.pad(b);
                let pad_cell = match b.pad_note() {
                    Some(note) => div()
                        .w(px(196.))
                        .px_2()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(note)
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(("pad", idx))
                                .w(px(130.))
                                .min_h(px(theme::MIN_TARGET_H))
                                .px_3()
                                .py_1()
                                .flex()
                                .items_center()
                                .rounded(px(theme::RADIUS_SM))
                                .border_1()
                                .text_sm()
                                .cursor_pointer()
                                .when(pad_capturing, |d| {
                                    d.bg(theme::accent_soft())
                                        .border_color(theme::accent())
                                        .text_color(theme::accent_text())
                                })
                                .when(!pad_capturing, |d| {
                                    d.border_color(theme::border_strong())
                                        .bg(theme::input_bg())
                                        .hover(|s| s.bg(theme::raised()))
                                })
                                .when(pad.is_none() && !pad_capturing, |d| {
                                    d.text_color(theme::muted())
                                })
                                .child(if pad_capturing {
                                    "Press button…".to_string()
                                } else {
                                    pad.map(|p| game_cfg::pad_label(p).to_owned())
                                        .unwrap_or_else(|| "—".into())
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.start_pad_capture(idx, cx)
                                    }),
                                ),
                        )
                        .when(pad.is_some(), |d| {
                            d.child(button(("unpad", idx), "Clear").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(c) = this.game_cfg.as_mut() {
                                        c.set_pad(&game_cfg::BINDS[idx], None);
                                    }
                                    cx.notify();
                                },
                            )))
                        })
                        .into_any_element(),
                };
                let key_button = div()
                    .id(("bind", idx))
                    .w(px(164.))
                    .min_h(px(theme::MIN_TARGET_H))
                    .px_3()
                    .py_1()
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .text_sm()
                    .cursor_pointer()
                    .when(capturing, |d| {
                        d.bg(theme::accent_soft())
                            .border_color(theme::accent())
                            .text_color(theme::accent_text())
                    })
                    .when(!capturing, |d| {
                        d.border_color(theme::border_strong())
                            .bg(theme::input_bg())
                            .hover(|s| s.bg(theme::raised()))
                    })
                    .when(bound.is_none() && !capturing, |d| {
                        d.text_color(theme::muted())
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.capturing = Some(idx);
                        this.pad_capturing = None;
                        this.pad_task = None;
                        window.focus(&this.capture_focus, cx);
                        cx.notify();
                    }));
                let row = div()
                    .px_4()
                    .py_2()
                    .min_h(px(44.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(divided, |d| d.border_b_1().border_color(theme::divider()))
                    .child(
                        div()
                            .w(px(164.))
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(theme::muted())
                            .child(b.label),
                    )
                    .child(key_button)
                    .child(div().w(px(62.)).flex_shrink_0().child(if bound.is_some() {
                        button(("unbind", idx), "Clear")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.capturing = Some(idx);
                                this.assign_key(None, cx);
                            }))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }))
                    .child(pad_cell)
                    .when(!conflicts.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme::error())
                                .child(format!("also {}", conflicts.join(", "))),
                        )
                    });
                card = card.child(row);
            }
            panels.push(card);
        }
        panels
    }

    fn game_page(&self, text_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Settings"))
                            .child(self.sub_tabs_control(cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child("Assetto Corsa game configuration"),
                    ),
            );

        let Some(c) = self.game_cfg.as_ref() else {
            let msg = self.game_error.clone().unwrap_or_else(|| "Loading…".into());
            return div()
                .id("game")
                .size_full()
                .child(
                    settings_column()
                        .py_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(header)
                        .child(
                            panel()
                                .p_4()
                                .text_sm()
                                .text_color(theme::error())
                                .child(msg),
                        ),
                );
        };

        let left_nav = div()
            .w(px(184.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(self.pad_label(NavAction::Secondary), |d, lbl| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_2p5()
                        .pb_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::faint())
                                .child("SECTIONS"),
                        )
                        .child(pad_badge(lbl)),
                )
            })
            .children(Tab::ALL.iter().enumerate().map(|(ti, &t)| {
                let active = self.game_tab == t;
                div()
                    .id(("game-sec", ti))
                    .role(gpui::Role::Button)
                    .aria_label(t.label())
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .min_h(px(theme::MIN_TARGET_H))
                    .px_3()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::active_pill())
                            .border_color(theme::active_pill_border())
                            .text_color(theme::text())
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| {
                        d.border_color(transparent_black())
                            .text_color(theme::muted())
                            .hover(|s| s.bg(theme::surface()).text_color(theme::text()))
                    })
                    .child(
                        icons::icon(game_tab_icon(t), 15.).text_color(if active {
                            theme::accent()
                        } else {
                            theme::muted()
                        }),
                    )
                    .child(t.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.game_tab = t;
                        this.capturing = None;
                        this.pad_capturing = None;
                        this.pad_task = None;
                        cx.notify();
                    }))
            }));

        let filtered: Vec<(usize, &Setting)> = self
            .game_settings
            .iter()
            .enumerate()
            .filter(|(_, s)| s.tab == self.game_tab)
            .collect();

        let mut panels: Vec<Div> = Vec::new();
        let mut i = 0;
        while i < filtered.len() {
            let group_name = filtered[i].1.group;
            let start = i;
            while i < filtered.len() && filtered[i].1.group == group_name {
                i += 1;
            }
            let mut card = group_card().child(group_header(group_name, None));
            for (offset, &(idx, s)) in filtered[start..i].iter().enumerate() {
                let divided = offset + 1 < (i - start);
                let row = div()
                    .px_4()
                    .py_2()
                    .min_h(px(44.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .when(divided, |d| d.border_b_1().border_color(theme::divider()))
                    .child(
                        div()
                            .w(px(180.))
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(theme::muted())
                            .child(s.label),
                    )
                    .child(self.game_control(idx, s, c, cx));
                card = card.child(row);
            }
            panels.push(card);
        }
        if self.game_tab == Tab::Keys {
            let hint_w = (text_w - 200. - PANEL_INSET).max(200.);
            panels.push(
                panel().child(
                    div()
                        .w(px(hint_w))
                        .text_sm()
                        .text_color(theme::muted())
                        .child(
                            "Keyboard: click a key, then press the new one (Esc cancels; Ctrl, Shift and Alt bind as the \
                             left-hand key). Controller: click its column, then press the button. Set Input method to \
                             Gamepad on the Controls tab to drive with it.",
                        ),
                ),
            );
            panels.extend(self.keybinds(c, cx));
        }

        div()
            .id("game")
            .track_focus(&self.capture_focus)
            .on_key_down(cx.listener(Self::capture_key))
            .on_modifiers_changed(cx.listener(Self::capture_modifier))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .child(
                settings_column()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .py_4()
                    .child(header)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_4()
                            .child(left_nav)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .children(panels),
                            ),
                    ),
            )
    }

    // ---------- views ----------

    fn ensure_events(&mut self, career: bool, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else { return; };
        if self.events.as_ref().is_some_and(|e| e.read(cx).root != root) && !self.game_running {
            self.events = None;
        }
        if self.events.is_none() {
            let driver = self.settings.driver_name.clone();
            let nationality = self.settings.nationality.clone();
            let proton = self.settings.proton.clone();
            let proton_input = self.settings.proton_input.clone();
            let view = cx.new(|cx| EventsView::new(root, career, driver, nationality, proton, proton_input, cx));
            cx.subscribe(&view, |this, _, event: &Running, cx| {
                this.game_running = event.0;
                if let Some(online) = &this.online { online.update(cx, |v, cx| v.set_running(event.0, cx)); }
                cx.notify();
            }).detach();
            view.update(cx, |view, cx| {
                view.set_running(self.game_running, cx);
                view.set_input_device(self.input_device, cx);
                view.set_connected_pad(self.connected_pad, cx);
            });
            self.events = Some(view);
        } else if let Some(view) = &self.events {
            view.update(cx, |view, cx| {
                view.configure(career, self.settings.driver_name.clone(), self.settings.nationality.clone(), self.settings.proton.clone(), self.settings.proton_input.clone(), cx);
                view.set_input_device(self.input_device, cx);
                view.set_connected_pad(self.connected_pad, cx);
            });
        }
    }

    fn ensure_mods(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            return;
        };
        if self.mods_view.as_ref().is_some_and(|m| m.read(cx).root != root) {
            self.mods_view = None;
        }
        if self.mods_view.is_none() {
            let view = cx.new(|cx| ModsView::new(root, cx));
            cx.subscribe(&view, |this, _, _: &ModsChanged, cx| {
                this.reload(cx);
            })
            .detach();
            cx.subscribe_in(&view, window, |this, _, event: &ModsNavigate, window, cx| {
                let target = match event.0 {
                    ModsTarget::Browser => Page::Browser,
                    ModsTarget::Install => Page::Install,
                };
                this.goto_page(target, window, cx);
            })
            .detach();
            cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                this.switch_sub_tab(event.0, window, cx);
            })
            .detach();
            view.update(cx, |v, cx| {
                v.set_input_device(self.input_device, cx);
                v.set_connected_pad(self.connected_pad, cx);
            });
            self.mods_view = Some(view);
        } else if let Some(view) = &self.mods_view {
            view.update(cx, |v, cx| {
                v.set_input_device(self.input_device, cx);
                v.set_connected_pad(self.connected_pad, cx);
            });
        }
    }

    fn ensure_apps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else {
            return;
        };
        if self.apps_view.as_ref().is_some_and(|v| v.read(cx).root != root) {
            self.apps_view = None;
        }
        if self.apps_view.is_none() {
            let view = cx.new(|cx| AppsView::new(root, cx));
            cx.subscribe_in(&view, window, |this, _, event: &AppsNavigate, window, cx| {
                let target = match event.0 {
                    AppsTarget::Browser => Page::Browser,
                    AppsTarget::Install => Page::Install,
                };
                this.goto_page(target, window, cx);
            })
            .detach();
            cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                this.switch_sub_tab(event.0, window, cx);
            })
            .detach();
            view.update(cx, |v, cx| {
                v.set_input_device(self.input_device, cx);
                v.set_connected_pad(self.connected_pad, cx);
            });
            self.apps_view = Some(view);
        } else if let Some(view) = &self.apps_view {
            view.update(cx, |v, cx| {
                v.set_input_device(self.input_device, cx);
                v.set_connected_pad(self.connected_pad, cx);
            });
        }
    }

    fn ensure_csp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else { return };
        if self.csp_view.as_ref().is_some_and(|v| v.read(cx).root != root) {
            self.csp_view = None;
        }
        let device = self.input_device;
        let pad = self.connected_pad;
        match &self.csp_view {
            Some(view) => view.update(cx, |v, cx| {
                v.set_input_device(device, cx);
                v.set_connected_pad(pad, cx);
            }),
            None => {
                let view = cx.new(|cx| CspView::new(root, cx));
                cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                    this.switch_sub_tab(event.0, window, cx);
                })
                .detach();
                view.update(cx, |v, cx| {
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                });
                self.csp_view = Some(view);
            }
        }
    }

    fn online_config(&self) -> LaunchConfig {
        LaunchConfig {
            driver: self.settings.driver_name.clone(),
            nationality: self.settings.nationality.clone(),
            proton: self.settings.proton.clone(),
            input: self.settings.proton_input.clone(),
            base: self.settings.last_quick_drive.clone().unwrap_or_default(),
        }
    }

    fn ensure_online(&mut self, source: OnlineSource, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else { return };
        if self.online.as_ref().is_some_and(|v| v.read(cx).root != root) && !self.game_running {
            self.online = None;
        }
        let config = self.online_config();
        let device = self.input_device;
        let pad = self.connected_pad;
        match &self.online {
            Some(view) => view.update(cx, |v, cx| {
                v.configure(config, cx);
                v.set_input_device(device, cx);
                v.set_connected_pad(pad, cx);
                v.set_source(source, cx);
            }),
            None => {
                let installed = Installed::new(&self.content.cars, &self.content.tracks);
                let running = self.game_running;
                let view = cx.new(|cx| OnlineView::new(root, source, installed, config, cx));
                cx.subscribe(&view, |this, _, event: &Running, cx| {
                    this.game_running = event.0;
                    if let Some(events) = &this.events { events.update(cx, |v, cx| v.set_running(event.0, cx)); }
                    cx.notify();
                })
                .detach();
                cx.subscribe(&view, |this, _, event: &OnlineActivity, _| {
                    let presence = event.0.clone().unwrap_or_else(ac_core::discord::Presence::idle);
                    this.discord.set(Some(presence));
                })
                .detach();
                cx.subscribe_in(&view, window, |this, _, event: &OpenBrowser, window, cx| {
                    let url = event.0.clone();
                    this.ensure_browser(window, cx);
                    if let Some(browser) = &this.browser {
                        browser.update(cx, |b, cx| {
                            b.open_url(&url, window, cx);
                            b.set_active(true, cx);
                        });
                    }
                    this.page = Page::Browser;
                    cx.notify();
                })
                .detach();
                cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                    this.switch_sub_tab(event.0, window, cx);
                })
                .detach();
                view.update(cx, |v, cx| {
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                    v.set_running(running, cx);
                });
                self.online = Some(view);
            }
        }
    }

    fn ensure_replays(&mut self, source: ReplaysSource, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else { return };
        if self.replays_view.as_ref().is_some_and(|v| v.read(cx).root != root) && !self.game_running {
            self.replays_view = None;
        }
        let config = ReplayLaunchConfig {
            proton: self.settings.proton.clone(),
            input: self.settings.proton_input.clone(),
        };
        let device = self.input_device;
        let pad = self.connected_pad;
        match &self.replays_view {
            Some(view) => {
                let content = self.content.clone();
                view.update(cx, |v, cx| {
                    v.configure(config);
                    v.set_content(content, cx);
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                    v.set_source(source, cx);
                })
            }
            None => {
                let running = self.game_running;
                let content = self.content.clone();
                let view = cx.new(|cx| ReplaysView::new(root, source, config, content, cx));
                cx.subscribe(&view, |this, _, event: &Running, cx| {
                    this.game_running = event.0;
                    if let Some(events) = &this.events { events.update(cx, |v, cx| v.set_running(event.0, cx)); }
                    if let Some(online) = &this.online { online.update(cx, |v, cx| v.set_running(event.0, cx)); }
                    cx.notify();
                })
                .detach();
                cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                    this.switch_sub_tab(event.0, window, cx);
                })
                .detach();
                cx.subscribe_in(&view, window, |this, _, event: &OpenSetupLink, window, cx| {
                    this.goto_page(Page::Setups, window, cx);
                    if let Some(setups) = &this.setups_view {
                        setups.update(cx, |v, cx| {
                            v.focus_combo(
                                event.car_id.clone(),
                                event.track_id.clone(),
                                event.setup_path.clone(),
                                cx,
                            );
                        });
                    }
                })
                .detach();
                view.update(cx, |v, cx| {
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                    v.set_running(running, cx);
                });
                self.replays_view = Some(view);
            }
        }
    }

    fn ensure_setups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.ac_root.clone() else { return };
        if self.setups_view.as_ref().is_some_and(|v| v.read(cx).root != root) {
            self.setups_view = None;
        }
        let active_car = self.selected_car().map(|c| c.id.clone());
        let active_track = self.selected_track().map(|t| t.track_id.clone());
        let device = self.input_device;
        let pad = self.connected_pad;
        match &self.setups_view {
            Some(view) => {
                let content = self.content.clone();
                view.update(cx, |v, cx| {
                    v.set_content(content, cx);
                    v.set_active_combo(active_car, active_track, cx);
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                });
            }
            None => {
                let content = self.content.clone();
                let view = cx.new(|cx| SetupsView::new(root, content, active_car, active_track, cx));
                cx.subscribe_in(&view, window, |this, _, event: &SwitchSubTab, window, cx| {
                    this.switch_sub_tab(event.0, window, cx);
                })
                .detach();
                view.update(cx, |v, cx| {
                    v.set_input_device(device, cx);
                    v.set_connected_pad(pad, cx);
                });
                self.setups_view = Some(view);
            }
        }
    }

    fn save_preset(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.quick_drive(cx) else {
            return self.set_status("Pick a car and a track first.", true, cx);
        };
        let typed = self.preset_name_input.read(cx).text();
        let default_name = match (self.selected_car(), self.selected_track()) {
            (Some(c), Some(t)) => format!("{} · {}", c.name, t.layout.name),
            _ => format!("{} @ {}", q.car_id, q.track_id),
        };
        let name = if typed.trim().is_empty() { default_name } else { typed };
        let preset = presets::new_preset(name.clone(), q);
        self.presets.insert(0, preset);
        if let Err(e) = presets::save(&self.presets) {
            self.presets.remove(0);
            return self.set_status(format!("Couldn't save preset: {e:#}"), true, cx);
        }
        self.preset_name_input.update(cx, |i, cx| i.set_text("", cx));
        self.preset_save_open = false;
        self.set_status(format!("Saved preset \"{name}\"."), false, cx);
    }

    fn apply_preset(&mut self, id: &str, go_drive: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = self.presets.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let q = preset.quick_drive;
        let c = &self.content;
        if let Some(ix) = c.cars.iter().position(|x| x.id == q.car_id) {
            self.car = Some(ix);
            self.skin = c.cars[ix].skins.iter().position(|s| s.id == q.skin_id).unwrap_or(0);
        }
        if let Some(ix) = c.tracks.iter().position(|t| {
            t.track_id == q.track_id && t.layout.layout_id == q.layout_id
        }).or_else(|| c.tracks.iter().position(|t| t.track_id == q.track_id)) {
            self.track = Some(ix);
        }
        match q.mode {
            Mode::Practice { minutes } => {
                self.mode = ModeKind::Practice;
                self.practice_minutes = minutes;
            }
            Mode::Hotlap => {
                self.mode = ModeKind::Hotlap;
            }
            Mode::TrackDay { minutes, opponents, ai_level } => {
                self.mode = ModeKind::TrackDay;
                self.trackday_minutes = minutes;
                self.opponents = opponents.clamp(1, 40);
                self.ai_level = ai_level.clamp(50, 100);
            }
            Mode::Race { laps, opponents, ai_level, starting_position } => {
                self.mode = ModeKind::Race;
                self.laps = laps.clamp(1, 200);
                self.opponents = opponents.clamp(1, 40);
                self.ai_level = ai_level.clamp(50, 100);
                self.start_position = starting_position.clamp(1, self.opponents + 1);
            }
            Mode::RaceWeekend { practice_minutes, qualifying_minutes, laps, opponents, ai_level } => {
                self.mode = ModeKind::RaceWeekend;
                self.weekend_practice = practice_minutes.min(120);
                self.weekend_qualifying = qualifying_minutes.clamp(5, 120);
                self.laps = laps.clamp(1, 200);
                self.opponents = opponents.clamp(1, 40);
                self.ai_level = ai_level.clamp(50, 100);
            }
            Mode::Drift { start } => {
                self.mode = ModeKind::Drift;
                self.drift_start = start;
            }
            Mode::Drag { matches, ai_level } => {
                self.mode = ModeKind::Drag;
                self.drag_matches = matches.clamp(1, 50);
                self.ai_level = ai_level.clamp(50, 100);
            }
        }
        self.ai_aggression = q.ai_aggression.min(100);
        if q.custom_grid && !q.opponents.is_empty() {
            let valid: Vec<Opponent> = q
                .opponents
                .into_iter()
                .filter(|o| c.cars.iter().any(|car| car.id == o.car_id))
                .collect();
            self.custom_grid = !valid.is_empty();
            self.custom_opponents = valid;
        } else {
            self.custom_grid = false;
            self.custom_opponents.clear();
        }
        let (tmin, tmax) = self.time_bounds();
        self.time_seconds = q.conditions.time_seconds.clamp(tmin, tmax);
        self.time_multiplier = if q.conditions.time_multiplier >= 0.0 {
            q.conditions.time_multiplier
        } else {
            1.0
        };
        let (amin, amax) = self.ambient_bounds();
        self.ambient = (q.conditions.ambient_c.round() as i32).clamp(amin, amax);
        if c.weather.iter().any(|w| w.id == q.conditions.weather_id) {
            self.weather_id = q.conditions.weather_id;
        }
        if c.csp_wfx.wfx_enabled {
            self.weather_controller = q
                .conditions
                .weather_controller
                .filter(|id| c.csp_wfx.controller(id).is_some());
            if let Some(wt) = q.conditions.csp_weather_type {
                self.csp_weather_type = wt;
            }
        }
        self.penalties = q.penalties;
        if go_drive && self.page != Page::QuickDrive {
            self.goto_page(Page::QuickDrive, window, cx);
        }
        self.set_status(format!("Loaded preset \"{}\".", preset.name), false, cx);
    }

    fn delete_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.preset_confirm_delete.as_deref() != Some(id) {
            self.preset_confirm_delete = Some(id.to_owned());
            cx.notify();
            return;
        }
        let backup = self.presets.clone();
        self.presets.retain(|p| p.id != id);
        self.preset_confirm_delete = None;
        if let Err(e) = presets::save(&self.presets) {
            self.presets = backup;
            return self.set_status(format!("Couldn't delete preset: {e:#}"), true, cx);
        }
        self.set_status("Deleted preset.", false, cx);
    }

    fn presets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count_text = if self.presets.len() == 1 {
            "1 saved combination".to_string()
        } else {
            format!("{} saved combinations", self.presets.len())
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Drive"))
                            .child(self.sub_tabs_control(cx)),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(count_text)),
            );

        let save_card = panel()
            .flex()
            .items_center()
            .gap_2p5()
            .child(div().w(px(340.)).flex().child(grow_input(self.preset_name_input.clone())))
            .child(
                primary_button_icon("preset-page-save", icons::SAVE, "Save current combo", None)
                    .on_click(cx.listener(|this, _, _, cx| this.save_preset(cx))),
            );

        let body = if self.presets.is_empty() {
            panel()
                .p_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(icons::icon(icons::DRIVE, 24.).text_color(theme::faint()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("No presets saved yet"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Pick a car, track, weather, and mode on Drive, then save it here for 1-click launching."),
                )
                .into_any_element()
        } else {
            let cards: Vec<_> = self
                .presets
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let q = &p.quick_drive;
                    let car_name = self
                        .content
                        .cars
                        .iter()
                        .find(|c| c.id == q.car_id)
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| q.car_id.clone());
                    let track_name = self
                        .content
                        .tracks
                        .iter()
                        .find(|t| t.track_id == q.track_id && t.layout.layout_id == q.layout_id)
                        .map(|t| t.layout.name.clone())
                        .unwrap_or_else(|| q.track_id.clone());
                    let weather_text = if let Some(ctrl_id) = q.conditions.weather_controller.as_deref() {
                        if let Some(ctrl) = self.content.csp_wfx.controller(ctrl_id) {
                            if ctrl.follows_weather {
                                format!(
                                    "{} ({})",
                                    csp::csp_weather_label(q.conditions.csp_weather_type.unwrap_or(15)),
                                    ctrl.name
                                )
                            } else {
                                ctrl.name.clone()
                            }
                        } else {
                            q.conditions.weather_id.clone()
                        }
                    } else {
                        self.content
                            .weather
                            .iter()
                            .find(|w| w.id == q.conditions.weather_id)
                            .map(|w| w.name.clone())
                            .unwrap_or_else(|| q.conditions.weather_id.clone())
                    };
                    let meta = format!(
                        "{} · {} · {:.0}°C · {}",
                        presets::mode_summary(&q.mode),
                        presets::time_summary(q.conditions.time_seconds),
                        q.conditions.ambient_c,
                        weather_text
                    );
                    let id_load = p.id.clone();
                    let id_del = p.id.clone();
                    let confirming = self.preset_confirm_delete.as_deref() == Some(p.id.as_str());
                    panel()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .truncate()
                                        .child(p.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme::muted())
                                        .truncate()
                                        .child(format!("{car_name} · {track_name}")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::faint())
                                        .truncate()
                                        .child(meta),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    button_icon(("preset-load", i), icons::PLAY, "Load")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_preset(&id_load, true, window, cx);
                                        })),
                                )
                                .child(
                                    danger_button(
                                        ("preset-del", i),
                                        if confirming { "Confirm" } else { "Delete" },
                                        confirming,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_preset(&id_del, cx);
                                    })),
                                ),
                        )
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(cards)
                .into_any_element()
        };

        div()
            .id("presets-page")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(theme::CONTENT_MAX_W + 32.))
                    .mx_auto()
                    .px_4()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(header)
                    .child(save_card)
                    .child(body),
            )
    }

    fn switch_sub_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pages = TABS[tab_of(self.page)].1;
        if let Some(&target) = pages.get(index) {
            self.goto_page(target, window, cx);
        }
    }

    fn goto_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.weather_menu = None;
        self.time_dragging = false;
        if matches!(page, Page::Career | Page::SpecialEvents) {
            self.ensure_events(page == Page::Career, cx);
        }
        if page == Page::InstalledMods {
            self.ensure_mods(window, cx);
        }
        if page == Page::Apps {
            self.ensure_apps(window, cx);
        }
        if page == Page::Browser {
            self.ensure_browser(window, cx);
        }
        if page == Page::Csp {
            self.ensure_csp(window, cx);
        }
        if let Some(source) = online_source(page) {
            self.ensure_online(source, window, cx);
        }
        if let Some(source) = replays_source(page) {
            self.ensure_replays(source, window, cx);
        }
        if page == Page::Setups {
            self.ensure_setups(window, cx);
        }
        if let Some(browser) = &self.browser {
            browser.update(cx, |browser, cx| browser.set_active(page == Page::Browser, cx));
        }
        if page == Page::Settings {
            self.clear_download_confirm = None;
            self.csp_rollback_confirm = None;
            self.csp_clear_backups_confirm = false;
            self.refresh_download_usage(cx);
            self.refresh_doctor_state(cx);
        }
        self.page = page;
        if page == Page::Game {
            self.open_game_page(cx);
        }
        cx.notify();
    }

    /// Moves the car or track selection (whichever list the page shows) by `delta` rows.
    fn pad_move(&mut self, delta: isize) {
        let tracks = match self.page {
            Page::Tracks => true,
            Page::Cars => false,
            _ => return,
        };
        if tracks {
            if self.tracks_view.is_empty() {
                return;
            }
            let pos = self.track.and_then(|t| self.tracks_view.iter().position(|&i| i == t));
            let next = step_index(pos, delta, self.tracks_view.len());
            self.track = Some(self.tracks_view[next]);
            self.track_scroll.scroll_to_item(next, ScrollStrategy::Center);
        } else {
            if self.cars_view.is_empty() {
                return;
            }
            let pos = self.car.and_then(|c| self.cars_view.iter().position(|&i| i == c));
            let next = step_index(pos, delta, self.cars_view.len());
            self.car = Some(self.cars_view[next]);
            self.skin = 0;
            self.car_scroll.scroll_to_item(next, ScrollStrategy::Center);
        }
    }

    /// Cycles the selected car's skin and keeps it visible in the Garage skin strip.
    fn step_skin(&mut self, delta: isize) {
        let n = self.selected_car().map(|c| c.skins.len()).unwrap_or(0);
        if n == 0 {
            return;
        }
        self.skin = (self.skin as isize + delta).rem_euclid(n as isize) as usize;
        self.skin_strip.scroll_to_item(self.skin);
    }

    /// Cycles through the selected track's layouts on the Tracks page.
    fn step_layout(&mut self, delta: isize) {
        let siblings = self.sibling_layouts();
        if siblings.len() < 2 {
            return;
        }
        let at = siblings.iter().position(|&i| Some(i) == self.track).unwrap_or(0) as isize;
        let next = (at + delta).rem_euclid(siblings.len() as isize) as usize;
        self.track = Some(siblings[next]);
        self.layout_strip.scroll_to_item(next);
    }

    pub(crate) fn glyph_device(&self) -> InputDevice {
        self.input_device.glyph_device(self.connected_pad)
    }

    fn pad_label(&self, a: NavAction) -> Option<&'static str> {
        self.connected_pad.map(|p| p.label(a))
    }

    fn set_connected_pad(&mut self, pad: Option<PadKind>, cx: &mut Context<Self>) {
        if self.connected_pad == pad {
            return;
        }
        self.connected_pad = pad;
        if let Some(events) = &self.events {
            events.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(mods_view) = &self.mods_view {
            mods_view.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(apps_view) = &self.apps_view {
            apps_view.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(csp_view) = &self.csp_view {
            csp_view.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(online) = &self.online {
            online.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(replays) = &self.replays_view {
            replays.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        if let Some(setups) = &self.setups_view {
            setups.update(cx, |v, cx| v.set_connected_pad(pad, cx));
        }
        cx.notify();
    }

    /// One controller press aimed at the launcher UI. Ignored while a bind is
    /// being captured, the game runs, or the window is in the background.
    fn pad_press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mute = std::time::Instant::now() + std::time::Duration::from_millis(400);
        if self.pad_capturing.is_some() || self.capturing.is_some() {
            self.pad_mute_until = Some(mute);
            return;
        }
        if self.pad_mute_until.is_some_and(|t| std::time::Instant::now() < t) {
            return;
        }
        if self.game_running || !window.is_window_active() {
            return;
        }
        if self.support_open {
            match name {
                "DPAD_LEFT" | "DPAD_UP" => self.support_focus = 0,
                "DPAD_RIGHT" | "DPAD_DOWN" => self.support_focus = 1,
                "A" => {
                    if self.support_focus == 0 {
                        self.copy_support_link(cx);
                    } else {
                        self.open_support_in_browser(cx);
                    }
                }
                "B" => self.close_support(cx),
                _ => {}
            }
            cx.notify();
            return;
        }
        if self.picker.is_some() {
            self.picker_press(name, window, cx);
            cx.notify();
            return;
        }
        if self.grid_editor_open {
            self.grid_press(name, window, cx);
            cx.notify();
            return;
        }
        if matches!(self.page, Page::Career | Page::SpecialEvents) && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self
                .events
                .as_ref()
                .is_some_and(|events| {
                    events.update(cx, |view, cx| {
                        view.set_input_device(device, cx);
                        view.pad(name, cx)
                    })
                });
            if handled || name != "B" {
                return;
            }
        }
        if self.page == Page::Csp && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self.csp_view.as_ref().is_some_and(|csp| {
                csp.update(cx, |view, cx| {
                    view.set_input_device(device, cx);
                    view.pad(name, cx)
                })
            });
            if handled || name != "B" {
                return;
            }
        }
        if replays_source(self.page).is_some() && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self.replays_view.as_ref().is_some_and(|replays| {
                replays.update(cx, |view, cx| {
                    view.set_input_device(device, cx);
                    view.pad(name, cx)
                })
            });
            if handled || name != "B" {
                return;
            }
        }
        if self.page == Page::Setups && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let action = crate::nav::from_pad(name);
            let handled = self.setups_view.as_ref().is_some_and(|setups| {
                setups.update(cx, |view, cx| {
                    view.set_input_device(device, cx);
                    action.is_some_and(|a| view.handle_nav(a, cx))
                })
            });
            if handled || name != "B" {
                return;
            }
        }
        if online_source(self.page).is_some() && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self.online.as_ref().is_some_and(|online| {
                online.update(cx, |view, cx| {
                    view.set_input_device(device, cx);
                    view.pad(name, window, cx)
                })
            });
            if handled || name != "B" {
                return;
            }
        }
        if self.page == Page::InstalledMods && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self
                .mods_view
                .as_ref()
                .is_some_and(|mods| {
                    mods.update(cx, |view, cx| {
                        view.set_input_device(device, cx);
                        view.pad(name, cx)
                    })
                });
            if handled || name != "B" {
                return;
            }
        }
        if self.page == Page::Apps && !matches!(name, "LSHOULDER" | "RSHOULDER" | "LTRIGGER" | "RTRIGGER") {
            let device = self.input_device;
            let handled = self.apps_view.as_ref().is_some_and(|apps| {
                apps.update(cx, |view, cx| {
                    view.set_input_device(device, cx);
                    view.pad(name, cx)
                })
            });
            if handled || name != "B" {
                return;
            }
        }
        let here = tab_of(self.page);
        let action = crate::nav::from_pad(name);
        match action {
            Some(NavAction::TabPrev) => {
                self.goto_page(TABS[(here + TABS.len() - 1) % TABS.len()].1[0], window, cx);
            }
            Some(NavAction::TabNext) => {
                self.goto_page(TABS[(here + 1) % TABS.len()].1[0], window, cx);
            }
            Some(NavAction::SubPrev) | Some(NavAction::SubNext) => {
                let pages = TABS[here].1;
                if pages.len() > 1 {
                    let at = pages.iter().position(|p| *p == self.page).unwrap_or(0);
                    let next = if action == Some(NavAction::SubNext) {
                        (at + 1) % pages.len()
                    } else {
                        (at + pages.len() - 1) % pages.len()
                    };
                    self.goto_page(pages[next], window, cx);
                }
            }
            _ if self.page == Page::QuickDrive => self.drive_press(name, window, cx),
            Some(NavAction::Up) => self.pad_move(-1),
            Some(NavAction::Down) => self.pad_move(1),
            Some(NavAction::Left) | Some(NavAction::Right) if self.page == Page::Cars => {
                self.step_skin(if action == Some(NavAction::Left) { -1 } else { 1 });
            }
            Some(NavAction::Left) | Some(NavAction::Right) if self.page == Page::Tracks => {
                self.step_layout(if action == Some(NavAction::Left) { -1 } else { 1 });
            }
            Some(NavAction::Confirm) if self.page == Page::Cars => {
                if self.car_issues_only {
                    self.car_issues_only = false;
                    self.refilter(cx);
                }
                self.open_picker(PickerKind::Car, window);
            }
            Some(NavAction::Confirm) if self.page == Page::Tracks => {
                if self.track_issues_only {
                    self.track_issues_only = false;
                    self.refilter(cx);
                }
                self.open_picker(PickerKind::Track, window);
            }
            Some(NavAction::Search) if self.page == Page::Cars => {
                if self.car_issues_only {
                    self.car_issues_only = false;
                    self.refilter(cx);
                }
                self.open_picker(PickerKind::Car, window);
                let h = self.car_filter.read(cx).focus_handle(cx);
                window.focus(&h, cx);
            }
            Some(NavAction::Search) if self.page == Page::Tracks => {
                if self.track_issues_only {
                    self.track_issues_only = false;
                    self.refilter(cx);
                }
                self.open_picker(PickerKind::Track, window);
                let h = self.track_filter.read(cx).focus_handle(cx);
                window.focus(&h, cx);
            }
            Some(NavAction::Menu) if self.page == Page::Cars => {
                if let Some(c) = self.selected_car() {
                    let dir = c.dir.clone();
                    cx.open_with_system(&dir);
                }
            }
            Some(NavAction::Menu) if self.page == Page::Tracks => {
                if let (Some(root), Some(t)) = (&self.ac_root, self.selected_track()) {
                    let dir = root.join("content").join("tracks").join(&t.track_id);
                    cx.open_with_system(&dir);
                }
            }
            Some(NavAction::Secondary) if self.page == Page::Game => {
                let at = Tab::ALL.iter().position(|&t| t == self.game_tab).unwrap_or(0);
                self.game_tab = Tab::ALL[(at + 1) % Tab::ALL.len()];
                self.capturing = None;
                self.pad_capturing = None;
                self.pad_task = None;
            }
            Some(NavAction::Secondary) if self.page == Page::Cars => self.step_skin(1),
            Some(NavAction::Secondary) if self.page == Page::Tracks => self.step_layout(1),
            Some(NavAction::Primary) if self.page == Page::Game => {
                if self.game_cfg.as_ref().is_some_and(|c| !c.dirty_files().is_empty()) {
                    self.save_game(&ClickEvent::default(), window, cx);
                }
            }
            Some(NavAction::Primary) if self.page == Page::Settings => {
                self.save_settings(&ClickEvent::default(), window, cx);
            }
            Some(NavAction::Back) if self.page != Page::QuickDrive => {
                self.goto_page(Page::QuickDrive, window, cx);
            }
            Some(NavAction::Primary) if matches!(self.page, Page::QuickDrive | Page::Cars | Page::Tracks) => {
                self.start_game(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_mod_url_in_browser(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_browser(window, cx);
        if let Some(browser) = &self.browser {
            browser.update(cx, |b, cx| {
                b.open_url(url, window, cx);
                b.set_active(true, cx);
            });
        }
        self.page = Page::Browser;
        cx.notify();
    }

    pub fn handle_uri(
        &mut self,
        uri: ac_core::uri::CmUri,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ac_core::uri::{CmUri, DownloadOutcome};
        match uri {
            CmUri::Launch => {}
            CmUri::JoinServer(invite) => {
                if self.ac_root.is_none() {
                    self.goto_page(Page::Settings, window, cx);
                    self.set_status(
                        "Set your Assetto Corsa folder in Settings before joining a server.",
                        true,
                        cx,
                    );
                    return;
                }
                self.goto_page(Page::Online, window, cx);
                if let Some(online) = self.online.clone() {
                    online.update(cx, |v, cx| v.open_invite(&invite, cx));
                }
            }
            CmUri::InstallMod { urls, .. } => {
                if self.ac_root.is_none() {
                    self.goto_page(Page::Settings, window, cx);
                    self.set_status(
                        "Set your Assetto Corsa folder in Settings before installing mods.",
                        true,
                        cx,
                    );
                    return;
                }
                if self.busy || self.download_working {
                    self.set_status(
                        "Wait for the current mod operation to finish before opening another link.",
                        true,
                        cx,
                    );
                    return;
                }
                let Some((first, rest)) = urls.split_first() else {
                    return;
                };
                if ac_core::uri::looks_like_archive_url(first) {
                    let direct_url = first.clone();
                    let extra_urls: Vec<String> = rest.to_vec();
                    self.goto_page(Page::Install, window, cx);
                    self.install_generation = self.install_generation.wrapping_add(1);
                    let generation = self.install_generation;
                    self.install = None;
                    self.set_status(format!("Downloading {direct_url}…"), false, cx);
                    cx.spawn_in(window, async move |this, cx| {
                        let url = direct_url.clone();
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                let created = std::cell::RefCell::new(None);
                                let outcome = ac_core::uri::download_archive(&url, |name| {
                                    let path = crate::browser_downloads::target_download_path(0, name)
                                        .map_err(anyhow::Error::from)?;
                                    *created.borrow_mut() = Some(path.clone());
                                    Ok(path)
                                });
                                if let Some(path) = created.into_inner() {
                                    crate::browser_downloads::finish_download(&path);
                                }
                                outcome
                            })
                            .await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            if this.install_generation != generation {
                                return;
                            }
                            match res {
                                Ok(DownloadOutcome::Downloaded { path, .. }) => {
                                    for extra in &extra_urls {
                                        this.open_mod_url_in_browser(extra, window, cx);
                                    }
                                    this.preview_archive(path, cx);
                                }
                                Ok(DownloadOutcome::NeedsBrowser) => {
                                    this.open_mod_url_in_browser(&direct_url, window, cx);
                                    for extra in &extra_urls {
                                        this.open_mod_url_in_browser(extra, window, cx);
                                    }
                                    this.set_status(
                                        "Mod link opened a web page; finish downloading in the Mod Browser.",
                                        false,
                                        cx,
                                    );
                                }
                                Err(e) => {
                                    this.open_mod_url_in_browser(&direct_url, window, cx);
                                    for extra in &extra_urls {
                                        this.open_mod_url_in_browser(extra, window, cx);
                                    }
                                    this.set_status(
                                        format!("Direct download failed ({e:#}); opened in Mod Browser."),
                                        true,
                                        cx,
                                    );
                                }
                            }
                        });
                    })
                    .detach();
                } else {
                    for url in &urls {
                        self.open_mod_url_in_browser(url, window, cx);
                    }
                    self.set_status(
                        "Opened mod link in the Mod Browser.",
                        false,
                        cx,
                    );
                }
            }
        }
    }

    pub fn start_uri_listener(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listener) = crate::ipc::start_listener() else {
            return;
        };
        self.uri_listener = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
                let mut pending = Vec::new();
                while let Ok(raw) = listener.rx.try_recv() {
                    pending.push(raw);
                }
                if pending.is_empty() {
                    continue;
                }
                let ok = this.update_in(cx, |this, window, cx| {
                    for raw in pending {
                        match ac_core::uri::parse(&raw) {
                            Ok(uri) => {
                                this.handle_uri(uri, window, cx);
                                cx.activate(true);
                            }
                            Err(e) => this.set_status(format!("Invalid acmanager:// link: {e:#}"), true, cx),
                        }
                    }
                });
                if ok.is_err() {
                    return;
                }
            }
        }));
    }

    #[cfg(target_os = "linux")]
    pub fn start_pad_nav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use ac_core::gamepad::Nav;
        let forced = PadKind::from_env();
        self.pad_nav = Some(cx.spawn_in(window, async move |this, cx| {
            let mut nav: Option<Nav> = None;
            let mut last_pad: Option<PadKind> = forced;
            let mut ticks = 0u32;
            loop {
                // Reopen periodically so a pad that connects, switches, or unplugs is picked up quickly.
                let poll_interval = if nav.is_some() { 180 } else { 90 };
                if ticks.is_multiple_of(poll_interval) {
                    nav = Nav::open().ok();
                    let detected = nav.as_ref().map(|n| {
                        if n.is_playstation() {
                            PadKind::PlayStation
                        } else {
                            PadKind::Xbox
                        }
                    });
                    let effective = forced.or(detected);
                    if effective != last_pad {
                        last_pad = effective;
                        let ok = this.update_in(cx, |this, _, cx| this.set_connected_pad(effective, cx));
                        if ok.is_err() {
                            return;
                        }
                    }
                }
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                ticks = ticks.wrapping_add(1);
                let Some(nav) = nav.as_mut() else { continue };
                let presses = nav.poll(std::time::Instant::now());
                if presses.is_empty() {
                    continue;
                }
                let pad_kind = if nav.is_playstation() {
                    PadKind::PlayStation
                } else {
                    PadKind::Xbox
                };
                let effective = forced.unwrap_or(pad_kind);
                let device = effective.input_device();
                for name in presses {
                    let ok = this.update_in(cx, |this, window, cx| {
                        if this.connected_pad != Some(effective) {
                            this.set_connected_pad(Some(effective), cx);
                        }
                        this.input_device = device;
                        this.pad_press(name, window, cx)
                    });
                    if ok.is_err() {
                        return;
                    }
                }
            }
        }));
    }

    /// One tab item in the single-row 52 px top navigation bar.
    fn tab_button(
        &self,
        index: usize,
        label: &'static str,
        active: bool,
        page: Page,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        div()
            .id(("tab", index))
            .role(gpui::Role::Button)
            .aria_label(label)
            .relative()
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(theme::TOP_BAR_H))
            .px_3()
            .text_sm()
            .cursor_pointer()
            .when(active, |d| {
                d.text_color(theme::text())
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!active, |d| {
                d.text_color(theme::muted())
                    .hover(|s| s.text_color(theme::text()))
            })
            .child(icons::icon(tab_icon(index), 15.).text_color(if active {
                theme::accent()
            } else {
                theme::muted()
            }))
            .child(label)
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_2()
                        .right_2()
                        .h(px(2.))
                        .rounded_t(px(2.))
                        .bg(theme::accent()),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| this.goto_page(page, window, cx)))
    }

    /// Inline sub-page segmented pill control for the active top tab, rendered inside each page header.
    fn sub_tabs_control(&self, cx: &mut Context<Self>) -> Div {
        let pages = TABS[tab_of(self.page)].1;
        if pages.len() <= 1 {
            return div();
        }
        let items = pages
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                chip(("subtab", i), page_label(p), p == self.page)
                    .on_click(cx.listener(move |this, _, window, cx| this.goto_page(p, window, cx)))
            })
            .collect();
        sub_tabs(
            items,
            self.pad_label(NavAction::SubPrev),
            self.pad_label(NavAction::SubNext),
        )
    }

    /// Single-row 52 px top navigation bar (no second sub-tab strip).
    fn tab_bar(&self, cx: &mut Context<Self>) -> Div {
        let here = tab_of(self.page);
        let mut tabs = div().flex().items_center().gap_0p5();
        for (i, (label, pages)) in TABS.iter().enumerate() {
            tabs = tabs.child(self.tab_button(i, label, i == here, pages[0], cx));
        }
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(px(theme::TOP_BAR_H))
            .px_4()
            .gap_3()
            .bg(theme::surface())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mr_3()
                    .flex_shrink_0()
                    .child(img(self.app_icon.clone()).size(px(24.)).flex_shrink_0())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text())
                            .child("Content Manager"),
                    ),
            )
            .when_some(self.pad_label(NavAction::TabPrev), |d, lbl| {
                d.child(pad_badge(lbl))
            })
            .child(tabs)
            .when_some(self.pad_label(NavAction::TabNext), |d, lbl| {
                d.child(pad_badge(lbl))
            })
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .children(self.update_pill(cx))
                    .child(self.support_button(cx)),
            )
    }

    /// Unified 48 px bottom footer bar: navigation hints on the left, status + page CTAs on the right.
    fn footer_bar(&self, status: SharedString, status_err: bool, cx: &mut Context<Self>) -> Div {
        let dev = self.glyph_device();
        let h = |a: NavAction, text: &str| hint(dev.label(a), text);
        if self.support_open {
            let hints = vec![
                hint(&format!("{} ↔", dev.label(NavAction::Left)), "Switch"),
                h(NavAction::Confirm, "Select"),
                h(NavAction::Back, "Close"),
            ];
            let status_el = (!status.is_empty()).then(|| {
                div()
                    .max_w(px(280.))
                    .text_xs()
                    .truncate()
                    .text_color(if status_err {
                        theme::error()
                    } else {
                        theme::muted()
                    })
                    .child(status)
                    .into_any_element()
            });
            return hint_bar(hints, status_el);
        }
        let mut hints = vec![
            h(NavAction::TabPrev, "Prev tab"),
            h(NavAction::TabNext, "Next tab"),
        ];
        match self.page {
            Page::Browser => {
                hints.push(h(NavAction::SubPrev, "Prev page"));
                hints.push(h(NavAction::SubNext, "Next page"));
                hints.push(h(NavAction::Back, "Back to Drive"));
                hints.push(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Web pages use mouse & keyboard"),
                );
            }
            Page::QuickDrive if self.weather_menu.is_some() || self.wfx_ctrl_menu.is_some() => {
                hints.push(hint(&format!("{} ↕", dev.label(NavAction::Up)), "Move"));
                hints.push(h(NavAction::Confirm, "Select"));
                hints.push(h(NavAction::Back, "Close"));
            }
            Page::QuickDrive => {
                let rows = self.drive_rows();
                let row = rows[self.drive_focus.min(rows.len() - 1)];
                let change = match row {
                    DriveRow::Time => "Move / ±15 min",
                    DriveRow::Car => "Move / skin",
                    DriveRow::Track | DriveRow::AiGrid => "Move",
                    _ => "Move / change",
                };
                hints.push(hint(&format!("{} ↕↔", dev.label(NavAction::Up)), change));
                match row {
                    DriveRow::Car => hints.push(h(NavAction::Confirm, "Change car")),
                    DriveRow::Track => hints.push(h(NavAction::Confirm, "Change track")),
                    DriveRow::AiGrid => hints.push(h(NavAction::Confirm, "Edit AI grid")),
                    DriveRow::WeatherPlan => hints.push(h(NavAction::Confirm, "Choose plan")),
                    DriveRow::Weather => hints.push(h(NavAction::Confirm, "Choose weather")),
                    DriveRow::Mode | DriveRow::Penalties | DriveRow::DriftStart => {
                        hints.push(h(NavAction::Confirm, "Toggle"))
                    }
                    _ => {}
                }
                hints.push(h(NavAction::Secondary, "Next skin"));
            }
            Page::Cars | Page::Tracks => {
                hints.push(hint(
                    &format!("{} ↕", dev.label(NavAction::Up)),
                    if self.page == Page::Cars { "Car" } else { "Track" },
                ));
                if self.page == Page::Cars && self.selected_car().is_some_and(|c| c.skins.len() > 1) {
                    hints.push(hint(&format!("{} ↔", dev.label(NavAction::Left)), "Skin"));
                }
                if self.page == Page::Tracks && self.sibling_layouts().len() > 1 {
                    hints.push(hint(&format!("{} ↔", dev.label(NavAction::Left)), "Layout"));
                }
                hints.push(h(NavAction::Confirm, "Change"));
                hints.push(h(NavAction::Search, "Search"));
                hints.push(h(NavAction::Menu, "Folder"));
                hints.push(h(NavAction::Back, "Drive"));
            }
            Page::Career => {
                hints.push(h(NavAction::Up, "Move"));
                hints.push(h(NavAction::Confirm, "Open / Start"));
                hints.push(h(NavAction::Secondary, "Config"));
                hints.push(h(NavAction::Search, "Refresh"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::SpecialEvents => {
                hints.push(h(NavAction::Up, "Move"));
                hints.push(h(NavAction::Confirm, "Start"));
                hints.push(h(NavAction::Secondary, "Difficulty"));
                hints.push(h(NavAction::Search, "Refresh"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::InstalledMods | Page::Apps => {
                hints.push(h(NavAction::SubPrev, "Prev page"));
                hints.push(h(NavAction::SubNext, "Next page"));
                hints.push(hint(&format!("{} ↕", dev.label(NavAction::Up)), "Move"));
                hints.push(h(NavAction::Confirm, "Toggle"));
                hints.push(h(NavAction::Secondary, "Filter"));
                hints.push(h(NavAction::Search, "Refresh"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::Csp => {
                hints.push(h(NavAction::SubPrev, "Prev page"));
                hints.push(h(NavAction::SubNext, "Next page"));
                hints.push(h(NavAction::Up, "Move"));
                hints.push(h(NavAction::Confirm, "Open / Toggle"));
                hints.push(h(NavAction::Secondary, "Revert"));
                hints.push(h(NavAction::Primary, "Save"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::Online | Page::OnlineFavourites | Page::OnlineRecent => match &self.online {
                Some(online) => {
                    for (action, text) in online.read(cx).hints() {
                        hints.push(h(action, text));
                    }
                }
                None => hints.push(h(NavAction::Back, "Back")),
            },
            Page::Replays | Page::PersonalBests | Page::Results => match &self.replays_view {
                Some(replays) => {
                    for (action, text) in replays.read(cx).hints() {
                        hints.push(h(action, text));
                    }
                }
                None => hints.push(h(NavAction::Back, "Back")),
            },
            Page::Setups => match &self.setups_view {
                Some(setups) => {
                    for (action, text) in setups.read(cx).hints() {
                        hints.push(h(action, text));
                    }
                }
                None => hints.push(h(NavAction::Back, "Back")),
            },
            Page::Presets => {
                hints.push(h(NavAction::SubPrev, "Prev page"));
                hints.push(h(NavAction::SubNext, "Next page"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::Game => {
                hints.push(h(NavAction::SubPrev, "Prev page"));
                hints.push(h(NavAction::SubNext, "Next page"));
                hints.push(h(NavAction::Secondary, "Next section"));
                hints.push(h(NavAction::Primary, "Save"));
                hints.push(h(NavAction::Back, "Back"));
            }
            Page::Install | Page::Settings => {
                if TABS[tab_of(self.page)].1.len() > 1 {
                    hints.push(h(NavAction::SubPrev, "Prev page"));
                    hints.push(h(NavAction::SubNext, "Next page"));
                }
                if self.page == Page::Settings {
                    hints.push(h(NavAction::Primary, "Save"));
                }
                hints.push(h(NavAction::Back, "Back"));
            }
        }

        // Resolve page-specific status override and actions so every screen shares one 48 px footer.
        let mut display_status = status;
        let mut display_err = status_err;
        let mut actions: Vec<gpui::AnyElement> = Vec::new();

        match self.page {
            Page::QuickDrive | Page::Cars | Page::Tracks => {
                if self.game_running {
                    actions.push(primary_button_disabled("go", "Running…").into_any_element());
                } else {
                    actions.push(
                        primary_button_icon(
                            "go",
                            icons::PLAY,
                            "Go!",
                            self.pad_label(NavAction::Primary),
                        )
                        .on_click(cx.listener(Self::go))
                        .into_any_element(),
                    );
                }
            }
            Page::Online | Page::OnlineFavourites | Page::OnlineRecent => {
                if let Some(online) = &self.online
                    && let Some((label, enabled)) = online.read(cx).primary(cx)
                {
                    let online = online.clone();
                    let btn = if enabled {
                        primary_button_icon(
                            "online-join",
                            icons::PLAY,
                            label,
                            self.pad_label(NavAction::Primary),
                        )
                        .on_click(move |_, _, cx| online.update(cx, |v, cx| v.join(cx)))
                    } else {
                        // Clicking while blocked explains why on the page.
                        primary_button_disabled("online-join", label)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                            .on_click(move |_, _, cx| online.update(cx, |v, cx| v.join(cx)))
                    };
                    actions.push(btn.into_any_element());
                }
            }
            Page::Career | Page::SpecialEvents => {
                if let Some(events) = &self.events
                    && let Some((label, enabled, ev_status)) = events.read(cx).primary()
                {
                    if let Some((msg, is_err)) = ev_status {
                        display_status = msg;
                        display_err = is_err;
                    }
                    let events = events.clone();
                    let btn = if enabled {
                        primary_button_icon(
                            "event-start",
                            icons::PLAY,
                            label,
                            self.pad_label(NavAction::Confirm),
                        )
                        .on_click(move |_, _, cx| events.update(cx, |v, cx| v.start(cx)))
                    } else {
                        primary_button_disabled("event-start", label)
                    };
                    actions.push(btn.into_any_element());
                }
            }
            Page::Game => {
                if let Some(c) = self.game_cfg.as_ref() {
                    let dirty = c.dirty_files();
                    if !display_err && display_status.is_empty() {
                        display_status = if dirty.is_empty() {
                            "All changes saved".into()
                        } else {
                            format!("Unsaved: {}", dirty.join(", ")).into()
                        };
                    }
                    if !dirty.is_empty() {
                        actions.push(
                            button("game-revert", "Revert")
                                .on_click(cx.listener(Self::revert_game))
                                .into_any_element(),
                        );
                        actions.push(
                            primary_button_icon(
                                "game-save",
                                icons::SAVE,
                                "Save",
                                self.pad_label(NavAction::Primary),
                            )
                            .on_click(cx.listener(Self::save_game))
                            .into_any_element(),
                        );
                    } else {
                        actions.push(
                            primary_button_disabled("game-save", "Save").into_any_element(),
                        );
                    }
                }
            }
            Page::Csp => {
                if let Some(csp) = &self.csp_view
                    && let Some((csp_status, csp_err, csp_dirty)) = csp.read(cx).footer_state()
                {
                    display_status = csp_status;
                    display_err = csp_err;
                    let csp_rev = csp.clone();
                    let csp_save = csp.clone();
                    if csp_dirty {
                        actions.push(
                            button_pad("csp-revert", "Revert", self.pad_label(NavAction::Secondary))
                                .on_click(move |_, _, cx| csp_rev.update(cx, |v, cx| v.revert(cx)))
                                .into_any_element(),
                        );
                        actions.push(
                            primary_button_icon(
                                "csp-save",
                                icons::SAVE,
                                "Save",
                                self.pad_label(NavAction::Primary),
                            )
                            .on_click(move |_, _, cx| csp_save.update(cx, |v, cx| v.save(cx)))
                            .into_any_element(),
                        );
                    } else {
                        actions.push(
                            primary_button_disabled("csp-save", "Save").into_any_element(),
                        );
                    }
                }
            }
            Page::Settings => {
                actions.push(
                    primary_button_icon(
                        "save-settings",
                        icons::SAVE,
                        "Save",
                        self.pad_label(NavAction::Primary),
                    )
                    .on_click(cx.listener(Self::save_settings))
                    .into_any_element(),
                );
            }
            _ => {}
        }

        let status_el = (!display_status.is_empty()).then(|| {
            div()
                .max_w(px(280.))
                .text_xs()
                .truncate()
                .text_color(if display_err {
                    theme::error()
                } else {
                    theme::muted()
                })
                .child(display_status)
        });
        let primary = div()
            .flex()
            .items_center()
            .gap_3()
            .children(status_el)
            .children(actions)
            .into_any_element();
        hint_bar(hints, Some(primary))
    }

    /// `−  value  +` control inside a recessed pill; single source of truth for keyboard, pad and mouse.
    fn stepper(&self, id: &'static str, value: String, row: DriveRow, value_w: f32, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .p(px(2.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::input_bg())
            .border_1()
            .border_color(theme::border_strong())
            .child(
                div()
                    .id((id, 0usize))
                    .role(gpui::Role::Button)
                    .aria_label("Decrease")
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icons::icon(icons::MINUS, 13.).text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| this.drive_adjust(row, -1, cx))),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(theme::divider()))
            .child(
                div()
                    .w(px(value_w))
                    .text_center()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(value),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(theme::divider()))
            .child(
                div()
                    .id((id, 1usize))
                    .role(gpui::Role::Button)
                    .aria_label("Increase")
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icons::icon(icons::PLUS, 13.).text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| this.drive_adjust(row, 1, cx))),
            )
    }

    fn open_weather_menu(&mut self) {
        self.wfx_ctrl_menu = None;
        if let Some(ctrl) = self.active_wfx_controller() {
            if !ctrl.follows_weather {
                return;
            }
            let types = self.content.csp_wfx.weather_types();
            let at = types
                .iter()
                .position(|t| t.id == self.csp_weather_type)
                .unwrap_or(0);
            if !types.is_empty() {
                self.weather_menu = Some(at);
                self.weather_scroll.scroll_to_item(at);
            }
        } else {
            let at = self
                .content
                .weather
                .iter()
                .position(|w| w.id == self.weather_id)
                .unwrap_or(0);
            if !self.content.weather.is_empty() {
                self.weather_menu = Some(at);
                self.weather_scroll.scroll_to_item(at);
            }
        }
    }

    fn focus_weather_option(&mut self, at: usize) {
        self.weather_menu = Some(at);
        self.weather_scroll.scroll_to_item(at);
    }

    fn open_wfx_ctrl_menu(&mut self) {
        if !self.content.csp_wfx.wfx_enabled {
            return;
        }
        self.weather_menu = None;
        let at = match self.weather_controller.as_deref() {
            Some(id) => self
                .content
                .csp_wfx
                .controllers
                .iter()
                .position(|c| c.id == id)
                .unwrap_or(self.content.csp_wfx.controllers.len()),
            None => self.content.csp_wfx.controllers.len(),
        };
        self.wfx_ctrl_menu = Some(at);
        self.wfx_ctrl_scroll.scroll_to_item(at);
    }

    fn focus_wfx_ctrl_option(&mut self, at: usize) {
        self.wfx_ctrl_menu = Some(at);
        self.wfx_ctrl_scroll.scroll_to_item(at);
    }

    /// Maps a window x coordinate on the time rail to a time of day, snapped to `TIME_STEP_DRAG`.
    fn set_time_from_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let rail = self.time_rail.get();
        let w = f32::from(rail.size.width);
        if w <= 0. {
            return;
        }
        let (tmin, tmax) = self.time_bounds();
        let f = (f32::from(x - rail.origin.x) / w).clamp(0., 1.);
        let raw = tmin as f32 + f * (tmax - tmin) as f32;
        let snapped = ((raw / TIME_STEP_DRAG as f32).round() as u32 * TIME_STEP_DRAG).clamp(tmin, tmax);
        if snapped != self.time_seconds {
            self.time_seconds = snapped;
            cx.notify();
        }
    }

    fn open_quick_drive(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::QuickDrive;
        cx.notify();
    }

    /// Focusable Drive rows for the current mode, top to bottom.
    fn drive_rows(&self) -> Vec<DriveRow> {
        use DriveRow::*;
        let mut rows = vec![Car, Track, Mode];
        match self.mode {
            ModeKind::Practice => rows.push(Minutes),
            ModeKind::Hotlap => {}
            ModeKind::TrackDay => {
                rows.push(Minutes);
                if !self.custom_grid {
                    rows.push(Opponents);
                }
                rows.extend([AiGrid, Ai, AiAggression]);
            }
            ModeKind::Race => {
                rows.push(Laps);
                if !self.custom_grid {
                    rows.push(Opponents);
                }
                rows.extend([AiGrid, Ai, AiAggression, Grid]);
            }
            ModeKind::RaceWeekend => {
                rows.extend([PracticeMinutes, QualifyingMinutes, Laps]);
                if !self.custom_grid {
                    rows.push(Opponents);
                }
                rows.extend([AiGrid, Ai, AiAggression]);
            }
            ModeKind::Drift => rows.push(DriftStart),
            ModeKind::Drag => rows.extend([DragMatches, AiGrid, Ai, AiAggression]),
        }
        rows.push(Penalties);
        if self.content.csp_wfx.wfx_enabled {
            rows.push(WeatherPlan);
        }
        rows.extend([Weather, Time, TimeSpeed, Temp]);
        rows
    }

    /// Changes the value behind `row` by `dir` (-1 / +1); Car cycles the skin.
    fn drive_adjust(&mut self, row: DriveRow, dir: i32, cx: &mut Context<Self>) {
        match row {
            DriveRow::Car => {
                let n = self.selected_car().map(|c| c.skins.len()).unwrap_or(0);
                if n > 0 {
                    self.skin = (self.skin as i32 + dir).rem_euclid(n as i32) as usize;
                }
            }
            DriveRow::Track | DriveRow::AiGrid => {}
            DriveRow::Mode => {
                let all = ModeKind::ALL;
                let at = all.iter().position(|m| *m == self.mode).unwrap_or(0) as i32;
                self.mode = all[(at + dir).rem_euclid(all.len() as i32) as usize];
            }
            DriveRow::Minutes => match self.mode {
                ModeKind::TrackDay => {
                    self.trackday_minutes = (self.trackday_minutes as i32 + dir * 5).clamp(0, 240) as u32;
                }
                _ => {
                    self.practice_minutes = (self.practice_minutes as i32 + dir * 5).clamp(0, 240) as u32;
                }
            },
            DriveRow::PracticeMinutes => {
                self.weekend_practice = (self.weekend_practice as i32 + dir * 5).clamp(0, 120) as u32;
            }
            DriveRow::QualifyingMinutes => {
                self.weekend_qualifying = (self.weekend_qualifying as i32 + dir * 5).clamp(5, 120) as u32;
            }
            DriveRow::Laps => self.laps = (self.laps as i32 + dir).clamp(1, 200) as u32,
            DriveRow::DragMatches => {
                self.drag_matches = (self.drag_matches as i32 + dir).clamp(1, 50) as u32;
            }
            DriveRow::DriftStart => {
                self.drift_start = match self.drift_start {
                    DriftStart::Pit => DriftStart::Start,
                    DriftStart::Start => DriftStart::Pit,
                };
            }
            DriveRow::Opponents => {
                self.opponents = (self.opponents as i32 + dir).clamp(1, 40) as u32;
                self.start_position = self.start_position.min(self.opponents + 1);
            }
            DriveRow::Ai => self.ai_level = (self.ai_level as i32 + dir).clamp(50, 100) as u32,
            DriveRow::AiAggression => {
                self.ai_aggression = (self.ai_aggression as i32 + dir * 5).clamp(0, 100) as u32;
            }
            DriveRow::Grid => {
                let max_pos = self.effective_opponent_count() as i32 + 1;
                self.start_position = (self.start_position as i32 + dir).clamp(1, max_pos) as u32;
            }
            DriveRow::Penalties => self.penalties = !self.penalties,
            DriveRow::WeatherPlan => {
                if self.content.csp_wfx.wfx_enabled {
                    let count = self.content.csp_wfx.controllers.len() + 1;
                    let cur = match self.weather_controller.as_deref() {
                        Some(id) => self
                            .content
                            .csp_wfx
                            .controllers
                            .iter()
                            .position(|c| c.id == id)
                            .unwrap_or(self.content.csp_wfx.controllers.len()),
                        None => self.content.csp_wfx.controllers.len(),
                    } as i32;
                    let next = (cur + dir).rem_euclid(count as i32) as usize;
                    self.weather_controller = self
                        .content
                        .csp_wfx
                        .controllers
                        .get(next)
                        .map(|c| c.id.clone());
                }
            }
            DriveRow::Time => {
                let (tmin, tmax) = self.time_bounds();
                // Step to the next/previous whole quarter hour, so a dragged 14:05 goes to 14:15 / 14:00.
                let (t, s) = (self.time_seconds, TIME_STEP_PAD);
                let next = if dir > 0 {
                    (t / s + 1) * s
                } else {
                    t.div_ceil(s).saturating_sub(1) * s
                };
                self.time_seconds = next.clamp(tmin, tmax);
            }
            DriveRow::TimeSpeed => {
                let at = TIME_MULTIPLIERS
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        ((*a - self.time_multiplier).abs())
                            .total_cmp(&((*b - self.time_multiplier).abs()))
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(2) as i32;
                let next = (at + dir).clamp(0, TIME_MULTIPLIERS.len() as i32 - 1) as usize;
                self.time_multiplier = TIME_MULTIPLIERS[next];
            }
            DriveRow::Temp => {
                let (lo, hi) = self.ambient_bounds();
                self.ambient = (self.ambient + dir).clamp(lo, hi);
            }
            DriveRow::Weather => {
                if let Some(ctrl) = self.active_wfx_controller() {
                    if ctrl.follows_weather {
                        let types = self.content.csp_wfx.weather_types();
                        if !types.is_empty() {
                            let at = types
                                .iter()
                                .position(|t| t.id == self.csp_weather_type)
                                .unwrap_or(0) as i32;
                            self.csp_weather_type =
                                types[(at + dir).rem_euclid(types.len() as i32) as usize].id;
                        }
                    }
                } else {
                    let n = self.content.weather.len();
                    if n > 0 {
                        let at = self
                            .content
                            .weather
                            .iter()
                            .position(|w| w.id == self.weather_id)
                            .unwrap_or(0) as i32;
                        self.weather_id =
                            self.content.weather[(at + dir).rem_euclid(n as i32) as usize].id.clone();
                    }
                }
            }
        }
        cx.notify();
    }

    /// One controller/keyboard press on the Drive page (tab/sub-tab buttons are handled earlier).
    fn drive_press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = crate::nav::from_pad(name) else {
            return;
        };
        if let Some(at) = self.wfx_ctrl_menu {
            let n = self.content.csp_wfx.controllers.len() + 1;
            match action {
                NavAction::Up if at > 0 => self.focus_wfx_ctrl_option(at - 1),
                NavAction::Down if at + 1 < n => self.focus_wfx_ctrl_option(at + 1),
                NavAction::Confirm => {
                    self.weather_controller = self
                        .content
                        .csp_wfx
                        .controllers
                        .get(at)
                        .map(|c| c.id.clone());
                    self.wfx_ctrl_menu = None;
                }
                NavAction::Back => self.wfx_ctrl_menu = None,
                NavAction::Primary => {
                    self.wfx_ctrl_menu = None;
                    self.start_game(cx);
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        if let Some(at) = self.weather_menu {
            let is_wfx = self.active_wfx_controller().is_some_and(|c| c.follows_weather);
            let n = if is_wfx {
                self.content.csp_wfx.weather_types().len()
            } else {
                self.content.weather.len()
            };
            match action {
                NavAction::Up if at > 0 => self.focus_weather_option(at - 1),
                NavAction::Down if at + 1 < n => self.focus_weather_option(at + 1),
                NavAction::Confirm => {
                    if is_wfx {
                        if let Some(wt) = self.content.csp_wfx.weather_types().get(at) {
                            self.csp_weather_type = wt.id;
                        }
                    } else if let Some(w) = self.content.weather.get(at) {
                        self.weather_id = w.id.clone();
                    }
                    self.weather_menu = None;
                }
                NavAction::Back => self.weather_menu = None,
                NavAction::Primary => {
                    self.weather_menu = None;
                    self.start_game(cx);
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        let rows = self.drive_rows();
        let at = self.drive_focus.min(rows.len() - 1);
        let row = rows[at];
        match action {
            NavAction::Up => {
                self.drive_focus = at.saturating_sub(1);
                let in_cond = matches!(
                    rows.get(self.drive_focus),
                    Some(
                        DriveRow::WeatherPlan
                            | DriveRow::Weather
                            | DriveRow::Time
                            | DriveRow::TimeSpeed
                            | DriveRow::Temp
                    )
                );
                self.drive_right_scroll.scroll_to_item(usize::from(in_cond));
            }
            NavAction::Down => {
                self.drive_focus = (at + 1).min(rows.len() - 1);
                let in_cond = matches!(
                    rows.get(self.drive_focus),
                    Some(
                        DriveRow::WeatherPlan
                            | DriveRow::Weather
                            | DriveRow::Time
                            | DriveRow::TimeSpeed
                            | DriveRow::Temp
                    )
                );
                self.drive_right_scroll.scroll_to_item(usize::from(in_cond));
            }
            NavAction::Left => self.drive_adjust(row, -1, cx),
            NavAction::Right => self.drive_adjust(row, 1, cx),
            NavAction::Confirm => match row {
                DriveRow::Car => {
                    if self.car_issues_only {
                        self.car_issues_only = false;
                        self.refilter(cx);
                    }
                    self.open_picker(PickerKind::Car, window);
                }
                DriveRow::Track => {
                    if self.track_issues_only {
                        self.track_issues_only = false;
                        self.refilter(cx);
                    }
                    self.open_picker(PickerKind::Track, window);
                }
                DriveRow::AiGrid => self.open_grid_editor(cx),
                DriveRow::Mode | DriveRow::Penalties | DriveRow::DriftStart => {
                    self.drive_adjust(row, 1, cx)
                }
                DriveRow::WeatherPlan => self.open_wfx_ctrl_menu(),
                DriveRow::Weather => self.open_weather_menu(),
                _ => {}
            },
            NavAction::Secondary => self.drive_adjust(DriveRow::Car, 1, cx),
            NavAction::Primary => self.start_game(cx),
            _ => {}
        }
    }

    fn picker_view(&self) -> &[usize] {
        match self.picker {
            Some(PickerKind::Track) => &self.tracks_view,
            _ => &self.cars_view,
        }
    }

    fn active_picker_view(&self) -> PickerView {
        match self.picker {
            Some(PickerKind::Track) => self.settings.track_picker_view,
            _ => self.settings.car_picker_view,
        }
    }

    fn active_picker_layout(&self) -> PickerLayout {
        picker_layout(self.picker_viewport_w, self.active_picker_view())
    }

    pub(crate) fn open_picker(&mut self, kind: PickerKind, window: &Window) {
        self.picker_viewport_w = f32::from(window.viewport_size().width);
        self.picker = Some(kind);
        self.sort_menu_open = false;
        self.sort_menu_focus = 0;
        self.view_menu_open = false;
        self.view_menu_focus = 0;
        let cols = self.active_picker_layout().cols.max(1);
        let current = match kind {
            PickerKind::Car => self.car,
            PickerKind::Track => self.track,
            PickerKind::GridAdd => self.car,
            PickerKind::GridReplace(slot) => self
                .custom_opponents
                .get(slot)
                .and_then(|o| self.content.cars.iter().position(|c| c.id == o.car_id)),
            PickerKind::InstallCar(item_idx) => self
                .install
                .as_ref()
                .and_then(|s| s.items.get(item_idx))
                .and_then(|i| i.target_car.as_deref())
                .and_then(|cid| self.content.cars.iter().position(|c| c.id == cid)),
        };
        let view = self.picker_view();
        self.picker_focus = current.and_then(|c| view.iter().position(|&i| i == c)).unwrap_or(0);
        self.picker_scroll.scroll_to_item(self.picker_focus / cols, ScrollStrategy::Center);
    }

    fn pick(&mut self, kind: PickerKind, ix: usize, cx: &mut Context<Self>) {
        match kind {
            PickerKind::Car => {
                self.car = Some(ix);
                self.skin = 0;
            }
            PickerKind::Track => self.track = Some(ix),
            PickerKind::GridAdd => self.grid_add_car(ix, cx),
            PickerKind::GridReplace(slot) => self.grid_replace_car(slot, ix, cx),
            PickerKind::InstallCar(item_idx) => {
                if let Some(car) = self.content.cars.get(ix) {
                    let car_id = car.id.clone();
                    if let Some(state) = &mut self.install
                        && let Some(item) = state.items.get_mut(item_idx)
                    {
                        if let Err(e) = item.set_target_car(&state.root, &car_id) {
                            self.set_status(format!("{e:#}"), true, cx);
                        } else {
                            self.status = None;
                        }
                    }
                }
            }
        }
        self.picker = None;
        self.sort_menu_open = false;
        self.view_menu_open = false;
        cx.notify();
    }

    fn toggle_sort_menu(&mut self, cx: &mut Context<Self>) {
        self.view_menu_open = false;
        if self.sort_menu_open {
            self.sort_menu_open = false;
        } else {
            self.sort_menu_open = true;
            self.sort_menu_focus = match self.picker {
                Some(k) if k.is_car() => CarSort::ALL
                    .iter()
                    .position(|s| *s == self.car_sort)
                    .unwrap_or(0),
                Some(PickerKind::Track) => TrackSort::ALL
                    .iter()
                    .position(|s| *s == self.track_sort)
                    .unwrap_or(0),
                _ => 0,
            };
        }
        cx.notify();
    }

    fn toggle_view_menu(&mut self, cx: &mut Context<Self>) {
        self.sort_menu_open = false;
        if self.view_menu_open {
            self.view_menu_open = false;
        } else {
            self.view_menu_open = true;
            self.view_menu_focus = if self.active_picker_view().is_list() { 1 } else { 0 };
        }
        cx.notify();
    }

    fn set_picker_view(&mut self, view: PickerView, cx: &mut Context<Self>) {
        match self.picker {
            Some(k) if k.is_car() => {
                self.settings.car_picker_view = view;
                if !view.is_list() {
                    self.last_car_grid = view;
                }
            }
            Some(PickerKind::Track) => {
                self.settings.track_picker_view = view;
                if !view.is_list() {
                    self.last_track_grid = view;
                }
            }
            _ => return,
        }
        if let Err(e) = self.settings.save() {
            self.set_status(format!("Couldn't save settings: {e:#}"), true, cx);
        }
        let cols = self.active_picker_layout().cols.max(1);
        self.picker_scroll
            .scroll_to_item(self.picker_focus / cols, ScrollStrategy::Center);
        cx.notify();
    }

    fn set_car_sort(&mut self, sort: CarSort, cx: &mut Context<Self>) {
        self.car_sort = sort;
        self.picker_focus = 0;
        self.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.refilter(cx);
    }

    fn set_track_sort(&mut self, sort: TrackSort, cx: &mut Context<Self>) {
        self.track_sort = sort;
        self.picker_focus = 0;
        self.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.refilter(cx);
    }

    fn set_picker_sort_desc(&mut self, desc: bool, cx: &mut Context<Self>) {
        match self.picker {
            Some(k) if k.is_car() => self.car_sort_desc = desc,
            Some(PickerKind::Track) => self.track_sort_desc = desc,
            _ => return,
        }
        self.picker_focus = 0;
        self.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.refilter(cx);
    }

    fn selected_brand_pos(&self) -> usize {
        self.car_brand.as_ref().map_or(0, |name| {
            let key = name.to_lowercase();
            self.content
                .car_brands
                .iter()
                .position(|brand| brand.name.to_lowercase() == key)
                .map_or(0, |pos| pos + 1)
        })
    }

    fn open_brand_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sort_menu_open = false;
        self.view_menu_open = false;
        let (cols, _) = picker_geometry(self.picker_viewport_w);
        let pos = self.selected_brand_pos();
        self.brand_menu_focus = Some(pos);
        self.brand_menu_scroll
            .scroll_to_item(pos / cols, ScrollStrategy::Center);
        self.focus_root(window, cx);
        cx.notify();
    }

    fn select_brand(&mut self, brand: Option<String>, cx: &mut Context<Self>) {
        self.brand_menu_focus = None;
        if self.car_brand == brand {
            cx.notify();
            return;
        }
        self.car_brand = brand;
        self.picker_focus = 0;
        self.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.refilter(cx);
    }

    fn brand_menu_press(&mut self, name: &str, pos: usize, cx: &mut Context<Self>) {
        let len = self.content.car_brands.len() + 1; // All brands is first.
        let pos = pos.min(len - 1);
        let (cols, _) = picker_geometry(self.picker_viewport_w);
        if let Some(next) = grid_step(name, pos, len, cols) {
            self.brand_menu_focus = Some(next);
            self.brand_menu_scroll
                .scroll_to_item(next / cols, ScrollStrategy::Center);
        } else if crate::nav::from_pad(name) == Some(NavAction::Confirm) {
            self.select_brand(self.brand_at(pos).map(|brand| brand.name.clone()), cx);
        } else if matches!(
            crate::nav::from_pad(name),
            Some(NavAction::Back | NavAction::SubPrev | NavAction::SubNext)
        ) {
            self.brand_menu_focus = None;
        }
    }

    fn brand_at(&self, pos: usize) -> Option<&CarBrand> {
        pos.checked_sub(1)
            .and_then(|i| self.content.car_brands.get(i))
    }

    fn picker_press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pos) = self.brand_menu_focus {
            self.brand_menu_press(name, pos, cx);
            return;
        }
        let kind = self.picker.unwrap_or(PickerKind::Car);
        if self.view_menu_open {
            let last_grid = if kind.is_car() {
                self.last_car_grid
            } else {
                self.last_track_grid
            };
            let active_col_ix = match self.active_picker_view() {
                PickerView::GridAuto => 2,
                PickerView::Grid3 => 3,
                PickerView::Grid4 => 4,
                PickerView::Grid5 => 5,
                PickerView::List => match last_grid {
                    PickerView::GridAuto => 2,
                    PickerView::Grid3 => 3,
                    PickerView::Grid4 => 4,
                    _ => 5,
                },
            };
            let action = crate::nav::from_pad(name);
            match action {
                Some(NavAction::Up) => {
                    if self.view_menu_focus >= 2 {
                        self.view_menu_focus = 1;
                    } else {
                        self.view_menu_focus = self.view_menu_focus.saturating_sub(1);
                    }
                }
                Some(NavAction::Down) => {
                    if self.view_menu_focus == 0 {
                        self.view_menu_focus = 1;
                    } else if self.view_menu_focus == 1 {
                        self.view_menu_focus = active_col_ix;
                    }
                }
                Some(NavAction::Left) if self.view_menu_focus > 2 => {
                    self.view_menu_focus -= 1;
                }
                Some(NavAction::Right) if (2..5).contains(&self.view_menu_focus) => {
                    self.view_menu_focus += 1;
                }
                Some(NavAction::Confirm) => {
                    let target = match self.view_menu_focus {
                        0 => last_grid,
                        1 => PickerView::List,
                        2 => PickerView::GridAuto,
                        3 => PickerView::Grid3,
                        4 => PickerView::Grid4,
                        _ => PickerView::Grid5,
                    };
                    self.set_picker_view(target, cx);
                }
                Some(NavAction::Back | NavAction::Menu) => self.view_menu_open = false,
                Some(NavAction::Secondary) => self.toggle_sort_menu(cx),
                Some(NavAction::Search) => {
                    if matches!(self.input_device, InputDevice::Xbox | InputDevice::PlayStation) {
                        self.view_menu_open = false;
                    } else {
                        self.view_menu_open = false;
                        let input = if kind.is_car() {
                            self.car_filter.clone()
                        } else {
                            self.track_filter.clone()
                        };
                        let h = input.read(cx).focus_handle(cx);
                        window.focus(&h, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        if self.sort_menu_open {
            let option_count = if kind.is_car() {
                CarSort::ALL.len()
            } else {
                TrackSort::ALL.len()
            };
            let asc_ix = option_count;
            let desc_ix = option_count + 1;
            let desc = if kind.is_car() {
                self.car_sort_desc
            } else {
                self.track_sort_desc
            };
            let action = crate::nav::from_pad(name);
            match action {
                Some(NavAction::Up) => {
                    if self.sort_menu_focus >= asc_ix {
                        self.sort_menu_focus = option_count.saturating_sub(1);
                    } else {
                        self.sort_menu_focus = self.sort_menu_focus.saturating_sub(1);
                    }
                }
                Some(NavAction::Down) => {
                    if self.sort_menu_focus + 1 < option_count {
                        self.sort_menu_focus += 1;
                    } else if self.sort_menu_focus + 1 == option_count {
                        self.sort_menu_focus = if desc { desc_ix } else { asc_ix };
                    }
                }
                Some(NavAction::Left) if self.sort_menu_focus == desc_ix => {
                    self.sort_menu_focus = asc_ix;
                }
                Some(NavAction::Right) if self.sort_menu_focus == asc_ix => {
                    self.sort_menu_focus = desc_ix;
                }
                Some(NavAction::Confirm) => {
                    if self.sort_menu_focus < option_count {
                        if kind.is_car() {
                            self.set_car_sort(CarSort::ALL[self.sort_menu_focus], cx);
                        } else {
                            self.set_track_sort(TrackSort::ALL[self.sort_menu_focus], cx);
                        }
                    } else if self.sort_menu_focus == asc_ix {
                        self.set_picker_sort_desc(false, cx);
                    } else {
                        self.set_picker_sort_desc(true, cx);
                    }
                }
                Some(NavAction::Back | NavAction::Secondary) => self.sort_menu_open = false,
                Some(NavAction::Menu) => self.toggle_view_menu(cx),
                Some(NavAction::Search) => {
                    if matches!(self.input_device, InputDevice::Xbox | InputDevice::PlayStation) {
                        self.toggle_view_menu(cx);
                    } else {
                        self.sort_menu_open = false;
                        let input = if kind.is_car() {
                            self.car_filter.clone()
                        } else {
                            self.track_filter.clone()
                        };
                        let h = input.read(cx).focus_handle(cx);
                        window.focus(&h, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        let len = self.picker_view().len();
        let cols = self.active_picker_layout().cols.max(1);
        let at = self.picker_focus.min(len.saturating_sub(1));
        if let Some(next) = grid_step(name, at, len, cols) {
            self.picker_focus = next;
            self.picker_scroll.scroll_to_item(next / cols, ScrollStrategy::Center);
            return;
        }
        let action = crate::nav::from_pad(name);
        match action {
            Some(NavAction::Confirm) => {
                if let Some(&ix) = self.picker_view().get(at) {
                    self.pick(kind, ix, cx);
                }
            }
            Some(NavAction::Back) => {
                self.sort_menu_open = false;
                self.view_menu_open = false;
                self.picker = None;
            }
            Some(NavAction::Search) => {
                if matches!(self.input_device, InputDevice::Xbox | InputDevice::PlayStation) {
                    self.toggle_view_menu(cx);
                } else {
                    let input = if kind.is_car() { self.car_filter.clone() } else { self.track_filter.clone() };
                    let h = input.read(cx).focus_handle(cx);
                    window.focus(&h, cx);
                }
            }
            Some(NavAction::Secondary) => self.toggle_sort_menu(cx),
            Some(NavAction::Menu) => self.toggle_view_menu(cx),
            Some(NavAction::TabPrev) if len > 0 => {
                let page = cols * if self.active_picker_view().is_list() { 6 } else { 3 };
                self.picker_focus = at.saturating_sub(page);
                self.picker_scroll.scroll_to_item(self.picker_focus / cols, ScrollStrategy::Center);
            }
            Some(NavAction::TabNext) if len > 0 => {
                let page = cols * if self.active_picker_view().is_list() { 6 } else { 3 };
                self.picker_focus = (at + page).min(len - 1);
                self.picker_scroll.scroll_to_item(self.picker_focus / cols, ScrollStrategy::Center);
            }
            Some(NavAction::SubPrev | NavAction::SubNext) if kind.is_car() => self.open_brand_menu(window, cx),
            _ => {}
        }
    }

    /// Keyboard on the Drive/Garage/Tracks pages and the picker, mapped onto the pad buttons.
    fn root_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing.is_some() || self.pad_capturing.is_some() {
            return;
        }
        let key = e.keystroke.key.as_str();
        if self.support_open {
            let name = match key {
                "left" | "up" => "DPAD_LEFT",
                "right" | "down" => "DPAD_RIGHT",
                "enter" | "space" => "A",
                "escape" => "B",
                _ => return,
            };
            self.input_device = InputDevice::Keyboard;
            self.pad_press(name, window, cx);
            cx.stop_propagation();
            return;
        }
        // Typing into a Settings field or the embedded browser is not navigation; Esc hands focus back.
        if self.page == Page::Settings
            && [
                &self.in_root,
                &self.in_driver,
                &self.in_nation,
                &self.in_proton,
                &self.in_download_dir,
                &self.in_discord_app_id,
            ]
            .iter()
            .any(|input| input.read(cx).is_focused(window))
        {
            if key == "escape" {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.page == Page::Browser
            && self.browser.as_ref().is_some_and(|b| b.read(cx).input_focused(window, cx))
        {
            if key == "escape" {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // Typing into an Online field (search, address, password) is not navigation.
        if online_source(self.page).is_some()
            && let Some(online) = self.online.clone()
            && online.read(cx).input_focused(window, cx)
        {
            if online.update(cx, |v, cx| v.input_key(key, window, cx)) {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // Typing into a CSP or Apps text field is not navigation; Esc hands focus back.
        if self.page == Page::Csp && self.csp_view.as_ref().is_some_and(|v| v.read(cx).input_focused(window, cx)) {
            if key == "escape" {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.page == Page::Apps
            && self
                .apps_view
                .as_ref()
                .is_some_and(|v| v.read(cx).is_text_focused(window, cx))
        {
            if key == "escape" {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if replays_source(self.page).is_some()
            && self
                .replays_view
                .as_ref()
                .is_some_and(|v| v.read(cx).input_focused(window, cx))
        {
            if matches!(key, "escape" | "down" | "enter") {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.car_filter.read(cx).is_focused(window) || self.track_filter.read(cx).is_focused(window) {
            if matches!(key, "escape" | "down" | "enter") {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let name = match (key, e.keystroke.modifiers.control) {
            ("up", _) => "DPAD_UP",
            ("down", _) => "DPAD_DOWN",
            ("left", _) => "DPAD_LEFT",
            ("right", _) => "DPAD_RIGHT",
            ("enter", true) => "START",
            ("enter", false) | ("space", _) => "A",
            ("escape", _) => "B",
            ("q", _) => "LSHOULDER",
            ("e", _) => "RSHOULDER",
            ("[", _) => "LTRIGGER",
            ("]", _) => "RTRIGGER",
            ("x", _) => "X",
            ("v", _) if self.picker.is_some() => "VIEW",
            ("/", _) => "Y",
            _ => return,
        };
        self.input_device = crate::nav::InputDevice::Keyboard;
        cx.stop_propagation();
        self.pad_press(name, window, cx);
    }

    pub fn focus_root(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.root_focus, cx);
    }

    /// A labelled, focusable Drive row inside a `group_card()`; the focus ring only shows for keyboard/pad.
    fn drive_row(
        &self,
        i: usize,
        label: &'static str,
        control: impl IntoElement,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.drive_row_el(
            i,
            div().text_sm().text_color(theme::muted()).child(label),
            control,
            divided,
            cx,
        )
    }

    fn drive_row_focused(&self, i: usize) -> bool {
        self.input_device.shows_focus()
            && self.picker.is_none()
            && self.weather_menu.is_none()
            && self.wfx_ctrl_menu.is_none()
            && !self.grid_editor_open
            && self.drive_focus == i
    }

    fn drive_row_el(
        &self,
        i: usize,
        label: impl IntoElement,
        control: impl IntoElement,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let focused = self.drive_row_focused(i);
        focus_ring(
            div()
                .id(("drow", i))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .min_h(px(42.))
                .px_3p5()
                .py_1()
                .rounded(px(theme::RADIUS_SM))
                .when(divided && !focused, |d| {
                    d.border_b_1().border_color(theme::divider())
                }),
            focused,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.drive_focus = i;
            cx.notify();
        }))
        .child(label)
        .child(control)
    }

    /// Stacked 7-mode selector (2 clean rows inside a recessed track) so every mode is 1 click away.
    fn mode_row(&self, i: usize, divided: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let focused = self.drive_row_focused(i);
        let pill = |m: ModeKind, cx: &mut Context<Self>| {
            let active = self.mode == m;
            div()
                .id(("mode-pill", m as usize))
                .role(gpui::Role::Button)
                .aria_label(m.label())
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .whitespace_nowrap()
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme::active_pill())
                        .border_color(theme::active_pill_border())
                        .text_color(theme::text())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |d| {
                    d.bg(transparent_black())
                        .border_color(transparent_black())
                        .text_color(theme::muted())
                        .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                })
                .child(m.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.drive_focus = i;
                    this.mode = m;
                    let max_pos = this.effective_opponent_count() + 1;
                    this.start_position = this.start_position.clamp(1, max_pos.max(1));
                    cx.notify();
                }))
        };

        let row1 = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(pill(ModeKind::Practice, cx))
            .child(pill(ModeKind::Hotlap, cx))
            .child(pill(ModeKind::TrackDay, cx))
            .child(pill(ModeKind::Race, cx));
        let row2 = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(pill(ModeKind::RaceWeekend, cx))
            .child(pill(ModeKind::Drift, cx))
            .child(pill(ModeKind::Drag, cx));

        focus_ring(
            div()
                .id(("drow", i))
                .flex()
                .flex_col()
                .gap_1p5()
                .px_3p5()
                .py_2()
                .rounded(px(theme::RADIUS_SM))
                .when(divided && !focused, |d| {
                    d.border_b_1().border_color(theme::divider())
                }),
            focused,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.drive_focus = i;
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_sm().text_color(theme::muted()).child("Mode"))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::faint())
                        .truncate()
                        .child(self.mode.tagline()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(theme::RADIUS_SM + 2.))
                .bg(theme::input_bg())
                .border_1()
                .border_color(theme::border())
                .child(row1)
                .child(row2),
        )
    }

    /// Time of day: label + current time on top, a full-width slider rail with hour ticks below.
    fn time_row(&self, i: usize, divided: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let is_24h = self.content.csp_wfx.conditions_24h;
        let (tmin, tmax) = self.time_bounds();
        let span = (tmax - tmin).max(1) as f32;
        let f = ((self.time_seconds.saturating_sub(tmin)) as f32 / span).clamp(0., 1.);
        let hour = self.time_seconds / 3600;
        let phase = if is_24h {
            match hour {
                0..=4 | 21..=24 => "Night",
                5..=7 => "Dawn",
                8..=10 => "Morning",
                11..=13 => "Midday",
                14..=16 => "Afternoon",
                _ => "Dusk",
            }
        } else {
            match hour {
                ..=10 => "Morning",
                11..=13 => "Midday",
                14..=16 => "Afternoon",
                _ => "Evening",
            }
        };
        let rail_bounds = self.time_rail.clone();
        // THUMB is 16px; the rail is inset by half of it so the thumb never overhangs at min/max.
        let thumb = 16.;
        let rail = div()
            .relative()
            .size_full()
            .child(canvas(move |b, _, _| rail_bounds.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(div().absolute().left_0().right_0().top(px(11.)).h(px(5.)).rounded_full().bg(theme::overlay()))
            .child(div().absolute().left_0().top(px(11.)).h(px(5.)).w(relative(f)).rounded_full().bg(theme::accent()))
            .child(
                div()
                    .absolute()
                    .top(px(5.5))
                    .left(relative(f))
                    .ml(px(-thumb / 2.))
                    .size(px(thumb))
                    .rounded_full()
                    .bg(theme::text())
                    .border_2()
                    .border_color(theme::accent()),
            );
        let slider = div()
            .id("time-slider")
            .h(px(26.))
            .px(px(thumb / 2.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.drive_focus = i;
                    this.time_dragging = true;
                    this.set_time_from_x(e.position.x, cx);
                    cx.notify();
                }),
            )
            .child(rail);
        let tick_labels: &[&str] = if is_24h { &TIME_TICKS_24H } else { &TIME_TICKS };
        let ticks = div().flex().justify_between().children(
            tick_labels.iter().map(|t| {
                div()
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(theme::faint())
                    .child(*t)
            }),
        );
        let focused = self.drive_row_focused(i);
        focus_ring(
            div()
                .id(("drow", i))
                .flex()
                .flex_col()
                .gap_1()
                .px_3p5()
                .py_2()
                .rounded(px(theme::RADIUS_SM))
                .when(divided && !focused, |d| {
                    d.border_b_1().border_color(theme::divider())
                }),
            focused,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.drive_focus = i;
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().text_sm().text_color(theme::muted()).child("Time of day"))
                        .when(is_24h, |d| d.child(badge("24h", BadgeTone::Ok))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_xs().text_color(theme::faint()).child(phase))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text())
                                .child(fmt_time(self.time_seconds)),
                        ),
                ),
        )
        .child(slider)
        .child(ticks)
    }

    /// WeatherFX controller / plan selector button (shown when CSP WeatherFX is active).
    fn wfx_ctrl_button(&self, cx: &mut Context<Self>) -> Div {
        let open = self.wfx_ctrl_menu.is_some();
        let label = match self.active_wfx_controller() {
            Some(c) if !c.follows_weather => format!("{} (Plan)", c.name),
            Some(c) => c.name.clone(),
            None => "Classic AC presets".into(),
        };
        let anchor = self.wfx_ctrl_anchor.clone();
        div()
            .relative()
            .w(px(210.))
            .child(
                div()
                    .id("wfx-ctrl-open")
                    .role(gpui::Role::Button)
                    .aria_label("WeatherFX plan")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .min_h(px(theme::MIN_TARGET_H))
                    .px_3()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(if open { theme::accent() } else { theme::border_strong() })
                    .bg(theme::input_bg())
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .when_some(
                        (self.drive_rows().get(self.drive_focus) == Some(&DriveRow::WeatherPlan))
                            .then(|| self.pad_label(NavAction::Confirm))
                            .flatten(),
                        |d, lbl| d.child(pad_badge(lbl)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(
                        icons::icon(
                            if open { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN },
                            13.,
                        )
                        .text_color(theme::muted()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.wfx_ctrl_menu.is_some() {
                            this.wfx_ctrl_menu = None;
                        } else {
                            this.drive_focus = this
                                .drive_rows()
                                .iter()
                                .position(|r| *r == DriveRow::WeatherPlan)
                                .unwrap_or(0);
                            this.open_wfx_ctrl_menu();
                        }
                        cx.notify();
                    })),
            )
            .child(canvas(move |b, _, _| anchor.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    fn wfx_ctrl_menu_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let focus = self.wfx_ctrl_menu?;
        if !self.content.csp_wfx.wfx_enabled {
            return None;
        }
        let anchor = self.wfx_ctrl_anchor.get();
        let vp_h = f32::from(window.viewport_size().height);
        let footer = theme::FOOTER_H + 1.;
        let gap = 4.;
        let count = self.content.csp_wfx.controllers.len() + 1;
        let full_h = count as f32 * WEATHER_ROW_H + 2. * WEATHER_MENU_PAD + 2.;
        let top = f32::from(anchor.origin.y);
        let bottom = f32::from(anchor.origin.y + anchor.size.height);
        let below = vp_h - footer - 8. - (bottom + gap);
        let above = top - gap - (theme::TOP_BAR_H + 8.);
        let (menu_top, menu_h) = if full_h <= below || below >= above {
            (bottom + gap, full_h.min(below))
        } else {
            let h = full_h.min(above);
            (top - gap - h, h)
        };
        let w = f32::from(anchor.size.width).max(260.);
        let left = f32::from(anchor.origin.x + anchor.size.width) - w;
        let shows = self.input_device.shows_focus();
        let mut list = div()
            .id("wfx-ctrl-menu-list")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.wfx_ctrl_scroll);

        for (i, ctrl) in self.content.csp_wfx.controllers.iter().enumerate() {
            let active = self.weather_controller.as_deref() == Some(ctrl.id.as_str());
            let id = ctrl.id.clone();
            let tag = if ctrl.follows_weather { "Static" } else { "Dynamic" };
            let row = div()
                .id(("wfx-ctrl-opt", i))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_2()
                .h(px(WEATHER_ROW_H))
                .px_3()
                .rounded(px(theme::RADIUS_SM))
                .text_sm()
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme::active_pill())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                })
                .when(!active, |d| {
                    d.text_color(theme::muted())
                        .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                })
                .child(div().flex_1().min_w_0().truncate().child(ctrl.name.clone()))
                .child(div().text_xs().text_color(theme::faint()).child(tag))
                .when(active, |d| d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.weather_controller = Some(id.clone());
                    this.wfx_ctrl_menu = None;
                    cx.notify();
                }));
            list = list.child(focus_ring(row, shows && focus == i));
        }

        // Legacy classic AC presets option.
        let classic_ix = self.content.csp_wfx.controllers.len();
        let classic_active = self.weather_controller.is_none();
        let classic_row = div()
            .id(("wfx-ctrl-opt", classic_ix))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_2()
            .h(px(WEATHER_ROW_H))
            .px_3()
            .rounded(px(theme::RADIUS_SM))
            .text_sm()
            .cursor_pointer()
            .when(classic_active, |d| {
                d.bg(theme::active_pill())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
            })
            .when(!classic_active, |d| {
                d.text_color(theme::muted())
                    .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
            })
            .child(div().flex_1().min_w_0().truncate().child("Classic AC presets"))
            .child(div().text_xs().text_color(theme::faint()).child("Legacy"))
            .when(classic_active, |d| {
                d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent()))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.weather_controller = None;
                this.wfx_ctrl_menu = None;
                cx.notify();
            }));
        list = list.child(focus_ring(classic_row, shows && focus == classic_ix));

        let menu = div()
            .id("wfx-ctrl-menu")
            .absolute()
            .left(px(left))
            .top(px(menu_top))
            .w(px(w))
            .h(px(menu_h))
            .p(px(WEATHER_MENU_PAD))
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border_strong())
            .shadow(vec![BoxShadow {
                color: theme::shadow().into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(20.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        Some(
            div()
                .id("wfx-ctrl-menu-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.wfx_ctrl_menu = None;
                        cx.notify();
                    }),
                )
                .child(menu)
                .into_any_element(),
        )
    }

    /// Weather selector button: CSP WeatherFX type, dynamic plan indicator, or classic AC preset.
    fn weather_button(&self, cx: &mut Context<Self>) -> Div {
        if let Some(ctrl) = self.active_wfx_controller()
            && !ctrl.follows_weather
        {
            return div()
                .w(px(210.))
                .min_h(px(theme::MIN_TARGET_H))
                .px_3()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(theme::border())
                .bg(theme::input_bg())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(theme::muted())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("Driven by {}", ctrl.name)),
                )
                .child(badge("Auto", BadgeTone::Ok));
        }

        let open = self.weather_menu.is_some();
        let name = if self.active_wfx_controller().is_some() {
            csp::csp_weather_label(self.csp_weather_type)
        } else {
            self.content
                .weather
                .iter()
                .find(|w| w.id == self.weather_id)
                .map(|w| w.name.clone())
                .unwrap_or_else(|| {
                    if self.weather_id.is_empty() {
                        "No weather found".into()
                    } else {
                        self.weather_id.clone()
                    }
                })
        };
        let anchor = self.weather_anchor.clone();
        div()
            .relative()
            .w(px(210.))
            .child(
                div()
                    .id("weather-open")
                    .role(gpui::Role::Button)
                    .aria_label("Weather")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .min_h(px(theme::MIN_TARGET_H))
                    .px_3()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(if open { theme::accent() } else { theme::border_strong() })
                    .bg(theme::input_bg())
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .when_some(
                        (self.drive_rows().get(self.drive_focus) == Some(&DriveRow::Weather))
                            .then(|| self.pad_label(NavAction::Confirm))
                            .flatten(),
                        |d, lbl| d.child(pad_badge(lbl)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        icons::icon(
                            if open { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN },
                            13.,
                        )
                        .text_color(theme::muted()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.weather_menu.is_some() {
                            this.weather_menu = None;
                        } else {
                            this.drive_focus = this
                                .drive_rows()
                                .iter()
                                .position(|r| *r == DriveRow::Weather)
                                .unwrap_or(0);
                            this.open_weather_menu();
                        }
                        cx.notify();
                    })),
            )
            .child(canvas(move |b, _, _| anchor.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    /// The open weather dropdown plus a click-away backdrop, placed below its button or above
    /// it when there is not enough room above the footer.
    fn weather_menu_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let focus = self.weather_menu?;
        let is_wfx = self.active_wfx_controller().is_some_and(|c| c.follows_weather);
        let wfx_types = if is_wfx {
            self.content.csp_wfx.weather_types()
        } else {
            Vec::new()
        };
        let count = if is_wfx {
            wfx_types.len()
        } else {
            self.content.weather.len()
        };
        if count == 0 {
            return None;
        }
        let anchor = self.weather_anchor.get();
        let vp_h = f32::from(window.viewport_size().height);
        let footer = theme::FOOTER_H + 1.;
        let gap = 4.;
        let full_h = count as f32 * WEATHER_ROW_H + 2. * WEATHER_MENU_PAD + 2.;
        let top = f32::from(anchor.origin.y);
        let bottom = f32::from(anchor.origin.y + anchor.size.height);
        let below = vp_h - footer - 8. - (bottom + gap);
        let above = top - gap - (theme::TOP_BAR_H + 8.);
        let (menu_top, menu_h) = if full_h <= below || below >= above {
            (bottom + gap, full_h.min(below))
        } else {
            let h = full_h.min(above);
            (top - gap - h, h)
        };
        let w = f32::from(anchor.size.width).max(WEATHER_MENU_MIN_W);
        let left = f32::from(anchor.origin.x + anchor.size.width) - w;
        let shows = self.input_device.shows_focus();
        let mut list = div()
            .id("weather-menu-list")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.weather_scroll);
        if is_wfx {
            for (i, wt) in wfx_types.iter().enumerate() {
                let active = wt.id == self.csp_weather_type;
                let id = wt.id;
                let row = div()
                    .id(("weather-opt", i))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .h(px(WEATHER_ROW_H))
                    .px_3()
                    .rounded(px(theme::RADIUS_SM))
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::active_pill())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                    })
                    .when(!active, |d| {
                        d.text_color(theme::muted())
                            .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(wt.label))
                    .when(wt.wet, |d| d.child(div().text_xs().text_color(theme::faint()).child("Wet")))
                    .when(active, |d| d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.csp_weather_type = id;
                        this.weather_menu = None;
                        cx.notify();
                    }));
                list = list.child(focus_ring(row, shows && focus == i));
            }
        } else {
            for (i, w) in self.content.weather.iter().enumerate() {
                let active = w.id == self.weather_id;
                let id = w.id.clone();
                let row = div()
                    .id(("weather-opt", i))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .h(px(WEATHER_ROW_H))
                    .px_3()
                    .rounded(px(theme::RADIUS_SM))
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::active_pill())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                    })
                    .when(!active, |d| {
                        d.text_color(theme::muted())
                            .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(w.name.clone()))
                    .when(active, |d| d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.weather_id = id.clone();
                        this.weather_menu = None;
                        cx.notify();
                    }));
                list = list.child(focus_ring(row, shows && focus == i));
            }
        }
        let menu = div()
            .id("weather-menu")
            .absolute()
            .left(px(left))
            .top(px(menu_top))
            .w(px(w))
            .h(px(menu_h))
            .p(px(WEATHER_MENU_PAD))
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border_strong())
            .shadow(vec![BoxShadow {
                color: theme::shadow().into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(20.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        Some(
            div()
                .id("weather-menu-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.weather_menu = None;
                        cx.notify();
                    }),
                )
                .child(menu)
                .into_any_element(),
        )
    }

    fn quick_drive_page(&self, car_h: f32, track_h: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let car = self.selected_car();
        let skin = car.and_then(|c| c.skins.get(self.skin));
        let track = self.selected_track();
        let skin_count = car.map(|c| c.skins.len()).unwrap_or(0);
        let shows = self.input_device.shows_focus() && self.picker.is_none();
        let rows = self.drive_rows();
        let at = self.drive_focus.min(rows.len() - 1);

        let top_header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(self.sub_tabs_control(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        button_icon(
                            "qd-preset-save-toggle",
                            if self.preset_save_open { icons::CLOSE } else { icons::BOOKMARK },
                            if self.preset_save_open { "Cancel" } else { "Save preset" },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.preset_save_open = !this.preset_save_open;
                            cx.notify();
                        })),
                    )
                    .when(!self.presets.is_empty(), |d| {
                        d.child(
                            button("qd-preset-manage", format!("Presets ({})", self.presets.len()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.goto_page(Page::Presets, window, cx);
                                })),
                        )
                    }),
            );

        let skin_label = skin
            .map(|s| format!("{}  ·  {}/{}", s.name, self.skin + 1, skin_count))
            .unwrap_or_else(|| "No skins".into());
        let car_sub = car
            .map(|c| [c.brand.clone(), c.class.clone(), c.year.clone()].into_iter().flatten().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" · "))
            .unwrap_or_default();
        let car_stage = div()
            .w_full()
            .rounded(px(theme::RADIUS_SM))
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::stage_top(), 0.),
                linear_color_stop(theme::stage_bottom(), 1.),
            ))
            .border_1()
            .border_color(theme::divider())
            .child(picture(skin.and_then(|s| s.preview.clone()), car_h).w_full());
        let car_card = focus_ring_card(
            div()
                .id("drive-car")
                .flex()
                .flex_col()
                .gap_2p5()
                .p_3p5()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::surface()),
            shows && at == 0,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.drive_focus = 0;
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .when_some(car.and_then(|c| c.badge.clone()), |d, b| {
                    d.child(car_badge(b, 36.))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::faint())
                                        .child("CAR"),
                                )
                                .when_some(
                                    car.filter(|c| c.health.has_errors())
                                        .and_then(|c| c.health.short_label()),
                                    |d, lbl| d.child(badge(lbl, BadgeTone::Warn)),
                                ),
                        )
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .truncate()
                                .child(car.map(|c| c.name.clone()).unwrap_or_else(|| "No car".into())),
                        )
                        .when(!car_sub.is_empty(), |d| {
                            d.child(div().text_xs().text_color(theme::muted()).truncate().child(car_sub))
                        }),
                )
                .child(
                    button_icon_pad(
                        "car-change",
                        icons::SWAP,
                        "Change car",
                        (at == 0).then(|| self.pad_label(NavAction::Confirm)).flatten(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.drive_focus = 0;
                        if this.car_issues_only {
                            this.car_issues_only = false;
                            this.refilter(cx);
                        }
                        this.open_picker(PickerKind::Car, window);
                        cx.notify();
                    })),
                ),
        )
        .child(car_stage)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    icon_button("skin-prev", icons::CHEVRON_LEFT, "Previous skin")
                        .on_click(cx.listener(|this, _, _, cx| this.drive_adjust(DriveRow::Car, -1, cx))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::muted())
                        .truncate()
                        .text_center()
                        .child(skin_label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(self.pad_label(NavAction::Secondary), |d, lbl| d.child(pad_badge(lbl)))
                        .child(
                            icon_button("skin-next", icons::CHEVRON_RIGHT, "Next skin")
                                .on_click(cx.listener(|this, _, _, cx| this.drive_adjust(DriveRow::Car, 1, cx))),
                        ),
                ),
        );

        let track_place = track
            .map(|t| [t.layout.city.clone(), t.layout.country.clone()].into_iter().flatten().collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        let track_size = track
            .map(|t| {
                format!(
                    "{} · {} pit boxes",
                    t.layout.length.as_deref().map(format_track_length).filter(|s| !s.is_empty()).unwrap_or_else(|| "length ?".into()),
                    t.layout.pitboxes.map(|p| p.to_string()).unwrap_or_else(|| "?".into())
                )
            })
            .unwrap_or_default();
        let track_card = focus_ring_card(
            div()
                .id("drive-track")
                .flex()
                .items_center()
                .gap_3p5()
                .p_3()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::surface()),
            shows && at == 1,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.drive_focus = 1;
            cx.notify();
        }))
        .child(picture(track.and_then(|t| t.layout.preview.clone()), track_h).w(px(track_h * 16. / 9.)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::faint())
                                .child("TRACK"),
                        )
                        .when_some(
                            track
                                .filter(|t| t.layout.health.has_errors())
                                .and_then(|t| t.layout.health.short_label()),
                            |d, lbl| d.child(badge(lbl, BadgeTone::Warn)),
                        ),
                )
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .truncate()
                        .child(track.map(|t| t.layout.name.clone()).unwrap_or_else(|| "No track".into())),
                )
                .when(!track_place.is_empty(), |d| {
                    d.child(div().text_xs().text_color(theme::muted()).truncate().child(track_place))
                })
                .child(div().text_xs().text_color(theme::faint()).truncate().child(track_size)),
        )
        .child(track_map(
            track.and_then(|t| t.layout.racing_line.clone()),
            track.and_then(|t| t.layout.outline.clone()),
            track_h,
        ))
        .child(
            button_icon_pad(
                "track-change",
                icons::SWAP,
                "Change",
                (at == 1).then(|| self.pad_label(NavAction::Confirm)).flatten(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.drive_focus = 1;
                if this.track_issues_only {
                    this.track_issues_only = false;
                    this.refilter(cx);
                }
                this.open_picker(PickerKind::Track, window);
                cx.notify();
            })),
        );

        let cond_start_ix = rows
            .iter()
            .position(|r| matches!(r, DriveRow::WeatherPlan | DriveRow::Weather))
            .unwrap_or(rows.len());
        let mut session_card = group_card().child(group_header("Session", None));
        let cond_meta: Option<SharedString> = if self.content.csp_wfx.wfx_enabled {
            Some(format!("WeatherFX · {}", self.content.csp_wfx.style_label()).into())
        } else if self.content.csp_wfx.conditions_24h {
            Some("CSP · 24h".into())
        } else {
            None
        };
        let mut cond_card = group_card().child(group_header("Conditions", cond_meta));

        let pitboxes = track.and_then(|t| t.layout.pitboxes);
        let eff_opps = self.effective_opponent_count();
        let over_pits = self.mode.has_ai() && pitboxes.is_some_and(|p| eff_opps + 1 > p);

        for (i, row) in rows.iter().enumerate().skip(2) {
            let row = *row;
            let in_cond = i >= cond_start_ix;
            let divided = if in_cond {
                i + 1 < rows.len()
            } else {
                i + 1 < cond_start_ix
            };
            let el = match row {
                DriveRow::Mode => self.mode_row(i, divided, cx),
                DriveRow::Minutes => {
                    let mins = if self.mode == ModeKind::TrackDay {
                        self.trackday_minutes
                    } else {
                        self.practice_minutes
                    };
                    let label = if mins == 0 {
                        "Unlimited".to_string()
                    } else {
                        format!("{mins} min")
                    };
                    self.drive_row(i, "Duration", self.stepper("minutes", label, row, 88., cx), divided, cx)
                }
                DriveRow::PracticeMinutes => {
                    let label = if self.weekend_practice == 0 {
                        "Skip".to_string()
                    } else {
                        format!("{} min", self.weekend_practice)
                    };
                    self.drive_row(i, "Practice", self.stepper("wk-prac", label, row, 88., cx), divided, cx)
                }
                DriveRow::QualifyingMinutes => self.drive_row(
                    i,
                    "Qualifying",
                    self.stepper("wk-qual", format!("{} min", self.weekend_qualifying), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::Laps => self.drive_row(
                    i,
                    if self.mode == ModeKind::RaceWeekend { "Race laps" } else { "Laps" },
                    self.stepper("laps", self.laps.to_string(), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::DragMatches => self.drive_row(
                    i,
                    "Matches",
                    self.stepper("drag-matches", self.drag_matches.to_string(), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::DriftStart => self.drive_row(
                    i,
                    "Start point",
                    segmented(vec![
                        chip("drift-pit", "Pit lane", self.drift_start == DriftStart::Pit).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.drift_start = DriftStart::Pit;
                                cx.notify();
                            }),
                        ),
                        chip("drift-start", "Grid", self.drift_start == DriftStart::Start).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.drift_start = DriftStart::Start;
                                cx.notify();
                            }),
                        ),
                    ]),
                    divided,
                    cx,
                ),
                DriveRow::Opponents => self.drive_row(
                    i,
                    "Opponents",
                    self.stepper("opponents", self.opponents.to_string(), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::AiGrid => {
                    let summary = self.grid_summary();
                    let grid_label = if self.mode == ModeKind::Drag {
                        "Opponent"
                    } else {
                        "AI grid"
                    };
                    let btn_label = if self.custom_grid { "Edit" } else { "Customize" };
                    let warn_text = if over_pits {
                        pitboxes.map(|p| format!("Exceeds {p} pit boxes"))
                    } else {
                        None
                    };
                    self.drive_row_el(
                        i,
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(div().text_sm().text_color(theme::muted()).child(grid_label))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if over_pits { theme::error() } else { theme::faint() })
                                    .truncate()
                                    .child(warn_text.unwrap_or(summary)),
                            ),
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .when(self.custom_grid, |d| {
                                d.child(
                                    button("grid-auto-inline", "Auto").on_click(cx.listener(
                                        |this, _, _, cx| this.reset_grid_to_auto(cx),
                                    )),
                                )
                            })
                            .child(
                                button_icon("grid-open", icons::USERS, btn_label).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.drive_focus = i;
                                        this.open_grid_editor(cx);
                                    }),
                                ),
                            ),
                        divided,
                        cx,
                    )
                }
                DriveRow::Ai => self.drive_row(
                    i,
                    "AI strength",
                    self.stepper("ai", format!("{}%", self.ai_level), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::AiAggression => self.drive_row(
                    i,
                    "AI aggression",
                    self.stepper("ai-aggr", format!("{}%", self.ai_aggression), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::Grid => self.drive_row(
                    i,
                    "Start position",
                    self.stepper("grid", format!("P{}", self.start_position), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::Penalties => self.drive_row(
                    i,
                    "Penalties",
                    segmented(vec![
                        chip("pen-on", "On", self.penalties).on_click(cx.listener(|this, _, _, cx| {
                            this.penalties = true;
                            cx.notify();
                        })),
                        chip("pen-off", "Off", !self.penalties).on_click(cx.listener(|this, _, _, cx| {
                            this.penalties = false;
                            cx.notify();
                        })),
                    ]),
                    divided,
                    cx,
                ),
                DriveRow::WeatherPlan => self.drive_row(
                    i,
                    "Weather plan",
                    self.wfx_ctrl_button(cx),
                    divided,
                    cx,
                ),
                DriveRow::Weather => {
                    let wet_warn = self.active_wfx_controller().is_some_and(|c| c.follows_weather)
                        && csp::is_wet_weather(self.csp_weather_type)
                        && !self.content.csp_wfx.rain_fx_enabled;
                    self.drive_row_el(
                        i,
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().text_sm().text_color(theme::muted()).child("Weather"))
                            .when(wet_warn, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::error())
                                        .child("RainFX is off in CSP"),
                                )
                            }),
                        self.weather_button(cx),
                        divided,
                        cx,
                    )
                }
                DriveRow::Time => self.time_row(i, divided, cx),
                DriveRow::TimeSpeed => self.drive_row(
                    i,
                    "Time speed",
                    self.stepper("time-mult", fmt_time_mult(self.time_multiplier), row, 88., cx),
                    divided,
                    cx,
                ),
                DriveRow::Temp => {
                    let coeff = self.active_weather_temp_coeff();
                    let road = race::road_temperature(self.time_seconds as f64, self.ambient as f64, coeff);
                    self.drive_row_el(
                        i,
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().text_color(theme::muted()).child("Air temperature"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .child(format!("Road {road:.0}°C at {}", fmt_time(self.time_seconds))),
                            ),
                        self.stepper("temp", format!("{}°C", self.ambient), row, 88., cx),
                        divided,
                        cx,
                    )
                }
                DriveRow::Car | DriveRow::Track => continue,
            };
            if in_cond {
                cond_card = cond_card.child(el);
            } else {
                session_card = session_card.child(el);
            }
        }

        let show_presets_strip = self.preset_save_open || !self.presets.is_empty();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .px_5()
            .py_3p5()
            .child(top_header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .child(
                        div()
                            .id("drive-left")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_3()
                            .overflow_y_scroll()
                            .child(car_card)
                            .child(track_card)
                            .when(show_presets_strip, |d| {
                                d.child(
                                    panel()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .when(self.preset_save_open, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(grow_input(self.preset_name_input.clone()))
                                                    .child(
                                                        primary_button_icon("qd-preset-save-confirm", icons::SAVE, "Save", None)
                                                            .on_click(cx.listener(|this, _, _, cx| this.save_preset(cx))),
                                                    ),
                                            )
                                        })
                                        .when(!self.presets.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme::faint())
                                                            .mr_1()
                                                            .child("PRESETS"),
                                                    )
                                                    .children(self.presets.iter().take(6).enumerate().map(|(i, p)| {
                                                        let id = p.id.clone();
                                                        chip(("qd-preset", i), p.name.clone(), false)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.apply_preset(&id, false, window, cx);
                                                            }))
                                                    })),
                                            )
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("drive-right")
                            .flex()
                            .flex_col()
                            .w(px(DRIVE_SESSION_W))
                            .flex_shrink_0()
                            .h_full()
                            .gap_3()
                            .overflow_y_scroll()
                            .track_scroll(&self.drive_right_scroll)
                            .child(session_card.flex_shrink_0())
                            .child(cond_card.flex_shrink_0()),
                    ),
            )
    }

    fn picker_card(&self, pos: usize, layout: PickerLayout, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let kind = self.picker.unwrap_or(PickerKind::Car);
        let w = layout.card_w;
        let focused = self.input_device.shows_focus()
            && !self.sort_menu_open
            && !self.view_menu_open
            && self.picker_focus == pos;
        // Tracks overlay their map and layout count: sibling layouts often share one preview image.
        let mut overlay: Option<(Option<Arc<ac_core::ai_line::RacingLine>>, Option<PathBuf>, usize)> = None;
        let (ix, title, sub, image, current, health) = match kind {
            PickerKind::Car
            | PickerKind::GridAdd
            | PickerKind::GridReplace(_)
            | PickerKind::InstallCar(_) => {
                let ix = self.cars_view[pos];
                let c = &self.content.cars[ix];
                let sub = [c.brand.clone(), c.class.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                let is_cur = match kind {
                    PickerKind::Car => self.car == Some(ix),
                    PickerKind::GridAdd => false,
                    PickerKind::GridReplace(slot) => self
                        .custom_opponents
                        .get(slot)
                        .is_some_and(|o| o.car_id == c.id),
                    PickerKind::InstallCar(item_idx) => self
                        .install
                        .as_ref()
                        .and_then(|s| s.items.get(item_idx))
                        .and_then(|i| i.target_car.as_deref())
                        == Some(c.id.as_str()),
                    PickerKind::Track => false,
                };
                (ix, c.name.clone(), sub, c.preview().map(|p| p.to_path_buf()), is_cur, &c.health)
            }
            PickerKind::Track => {
                let ix = self.tracks_view[pos];
                let t = &self.content.tracks[ix];
                let sub = [t.layout.country.clone(), t.layout.length.as_deref().map(format_track_length)]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let layouts = self.content.tracks.iter().filter(|e| e.track_id == t.track_id).count();
                overlay = Some((t.layout.racing_line.clone(), t.layout.outline.clone(), layouts));
                (ix, t.layout.name.clone(), sub, t.layout.preview.clone().or_else(|| t.layout.outline.clone()), self.track == Some(ix), &t.layout.health)
            }
        };
        let health_pill = health.short_label().map(|lbl| (lbl, health.has_errors()));
        let map_side = (layout.img_h * 0.42).clamp(48., 88.);
        let media = div()
            .relative()
            .w_full()
            .child(picture(image, layout.img_h).w_full())
            .when_some(health_pill, |d, (lbl, is_err)| {
                d.child(
                    div()
                        .absolute()
                        .right(px(6.))
                        .top(px(6.))
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::scrim())
                        .border_1()
                        .border_color(if is_err { theme::error_border() } else { theme::border() })
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if is_err { theme::error() } else { theme::text() })
                        .child(
                            icons::icon(icons::ALERT, 11.)
                                .text_color(if is_err { theme::error() } else { theme::muted() }),
                        )
                        .child(lbl),
                )
            })
            .when_some(overlay, |d, (line, outline, layouts)| {
                d.when(line.is_some() || outline.is_some(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(6.))
                            .bottom(px(6.))
                            .p_1()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::scrim())
                            .child(track_map(line, outline, map_side)),
                    )
                })
                .when(layouts > 1, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(6.))
                            .top(px(6.))
                            .px_2()
                            .py_0p5()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::scrim())
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{layouts} layouts")),
                    )
                })
            });
        focus_ring(
            div()
                .id(("pcard", pos))
                .w(px(w))
                .h(px(layout.card_h))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded(px(theme::RADIUS_MD))
                .border_1()
                .cursor_pointer()
                .when(current, |d| {
                    d.bg(theme::active_pill())
                        .border_color(theme::accent_border())
                })
                .when(!current, |d| {
                    d.bg(theme::surface())
                        .border_color(theme::border())
                        .hover(|s| s.bg(theme::raised()).border_color(theme::border_strong()))
                }),
            focused,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.pick(kind, ix, cx)))
        .child(media)
        .child(two_lines(title, sub, Some((w - 28.).max(80.))))
    }

    fn picker_list_row(&self, pos: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let kind = self.picker.unwrap_or(PickerKind::Car);
        let focused = self.input_device.shows_focus()
            && !self.sort_menu_open
            && !self.view_menu_open
            && self.picker_focus == pos;

        let stat_col = |label: &'static str, value: String, width: f32| {
            div()
                .w(px(width))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::faint())
                        .child(label),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .whitespace_nowrap()
                        .truncate()
                        .max_w_full()
                        .child(value),
                )
        };

        let tag_strip = |tags: &[String]| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .overflow_hidden()
                .children(tags.iter().take(4).map(|tag| {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(theme::raised())
                        .text_xs()
                        .text_color(theme::muted())
                        .whitespace_nowrap()
                        .child(tag.clone())
                }))
        };

        match kind {
            PickerKind::Car
            | PickerKind::GridAdd
            | PickerKind::GridReplace(_)
            | PickerKind::InstallCar(_) => {
                let ix = self.cars_view[pos];
                let c = &self.content.cars[ix];
                let current = match kind {
                    PickerKind::Car => self.car == Some(ix),
                    PickerKind::GridReplace(slot) => self
                        .custom_opponents
                        .get(slot)
                        .is_some_and(|o| o.car_id == c.id),
                    PickerKind::InstallCar(item_idx) => self
                        .install
                        .as_ref()
                        .and_then(|s| s.items.get(item_idx))
                        .and_then(|i| i.target_car.as_deref())
                        == Some(c.id.as_str()),
                    _ => false,
                };
                let meta = [
                    c.brand.clone(),
                    c.class.clone(),
                    c.year.clone(),
                    c.country.clone(),
                ]
                .into_iter()
                .flatten()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");

                let bhp_val = car_spec(c, "bhp").unwrap_or("--").to_string();
                let torque_val = car_spec(c, "torque").unwrap_or("--").to_string();
                let weight_val = car_spec(c, "weight").unwrap_or("--").to_string();
                let skins_val = if c.skins.is_empty() {
                    "--".to_string()
                } else {
                    c.skins.len().to_string()
                };
                let stats = div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(stat_col("POWER", bhp_val, 88.))
                    .child(stat_col("TORQUE", torque_val, 88.))
                    .child(stat_col("WEIGHT", weight_val, 80.))
                    .child(stat_col("SKINS", skins_val, 48.));

                focus_ring(
                    div()
                        .id(("prow-item", pos))
                        .w_full()
                        .h(px(PICK_LIST_CARD_H))
                        .px_3()
                        .py_2()
                        .rounded(px(theme::RADIUS_MD))
                        .flex()
                        .items_center()
                        .gap_4()
                        .cursor_pointer()
                        .when(current, |d| d.bg(theme::overlay()))
                        .when(!current, |d| d.bg(theme::surface()).hover(|s| s.bg(theme::raised()))),
                    focused,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick(kind, ix, cx)))
                .child(picture(c.preview().map(|p| p.to_path_buf()), 76.).w(px(136.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .when_some(c.badge.clone(), |d, b| {
                                    d.child(
                                        img(b)
                                            .size(px(20.))
                                            .flex_shrink_0()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(c.name.clone()),
                                )
                                .when_some(c.health.short_label(), |d, lbl| {
                                    d.child(
                                        badge(
                                            lbl,
                                            if c.health.has_errors() {
                                                BadgeTone::Warn
                                            } else {
                                                BadgeTone::Neutral
                                            },
                                        )
                                        .flex_shrink_0(),
                                    )
                                }),
                        )
                        .when(!meta.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .truncate()
                                    .child(meta),
                            )
                        })
                        .when(!c.tags.is_empty(), |d| d.child(tag_strip(&c.tags))),
                )
                .child(stats)
            }
            PickerKind::Track => {
                let ix = self.tracks_view[pos];
                let t = &self.content.tracks[ix];
                let l = &t.layout;
                let current = self.track == Some(ix);
                let place = [l.country.clone(), l.city.clone()]
                    .into_iter()
                    .flatten()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let meta = if place.is_empty() { t.key() } else { place };

                let length_val = l
                    .length
                    .as_deref()
                    .map(format_track_length)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "--".into());
                let pits_val = l
                    .pitboxes
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "--".into());

                focus_ring(
                    div()
                        .id(("prow-item", pos))
                        .w_full()
                        .h(px(PICK_LIST_CARD_H))
                        .px_3()
                        .py_2()
                        .rounded(px(theme::RADIUS_MD))
                        .flex()
                        .items_center()
                        .gap_4()
                        .cursor_pointer()
                        .when(current, |d| d.bg(theme::overlay()))
                        .when(!current, |d| d.bg(theme::surface()).hover(|s| s.bg(theme::raised()))),
                    focused,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick(kind, ix, cx)))
                .child(picture(l.preview.clone(), 76.).w(px(136.)))
                .child(
                    div()
                        .size(px(76.))
                        .flex_shrink_0()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg())
                        .border_1()
                        .border_color(theme::border())
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(track_map(l.racing_line.clone(), l.outline.clone(), 74.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(l.name.clone()),
                                )
                                .when_some(l.health.short_label(), |d, lbl| {
                                    d.child(
                                        badge(
                                            lbl,
                                            if l.health.has_errors() {
                                                BadgeTone::Warn
                                            } else {
                                                BadgeTone::Neutral
                                            },
                                        )
                                        .flex_shrink_0(),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .truncate()
                                .child(meta),
                        )
                        .when(!l.tags.is_empty(), |d| d.child(tag_strip(&l.tags))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(stat_col("LENGTH", length_val, 88.))
                        .child(stat_col("PITS", pits_val, 52.)),
                )
            }
        }
    }

    fn brand_card(
        &self,
        pos: usize,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let brand = self.brand_at(pos);
        let label = brand.map_or("All brands", |brand| brand.name.as_str());
        let choice = brand.map(|brand| brand.name.clone());
        let (_, w) = picker_geometry(self.picker_viewport_w);
        focus_ring(
            div()
                .id(("brand-card", pos))
                .w(px(w))
                .h(px(BRAND_CARD_H))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_2()
                .rounded(px(theme::RADIUS_MD))
                .cursor_pointer()
                .when(pos == selected, |d| d.bg(theme::overlay()))
                .when(pos != selected, |d| {
                    d.bg(theme::surface()).hover(|s| s.bg(theme::raised()))
                }),
            self.input_device.shows_focus() && self.brand_menu_focus == Some(pos),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.select_brand(choice.clone(), cx)))
        .when_some(brand.and_then(|brand| brand.badge.clone()), |d, badge| {
            d.child(picture(Some(badge), 54.).w_full())
        })
        .child(
            div()
                .w(px(w - 24.))
                .text_center()
                .truncate()
                .child(label.to_owned()),
        )
    }

    fn brand_menu(&self, cx: &mut Context<Self>) -> Div {
        let (cols, _) = picker_geometry(self.picker_viewport_w);
        let len = self.content.car_brands.len() + 1;
        let grid = uniform_list(
            "brand-grid",
            len.div_ceil(cols),
            cx.processor(|this, range: Range<usize>, _, cx| {
                let (cols, _) = picker_geometry(this.picker_viewport_w);
                let len = this.content.car_brands.len() + 1;
                let selected = this.selected_brand_pos();
                range
                    .map(|row| {
                        let mut tiles = div()
                            .id(("brand-row", row))
                            .flex()
                            .gap_3()
                            .h(px(BRAND_CARD_H + 12.))
                            .w_full();
                        for pos in row * cols..((row + 1) * cols).min(len) {
                            tiles = tiles.child(this.brand_card(pos, selected, cx));
                        }
                        tiles
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.brand_menu_scroll)
        .flex_1()
        .px_6();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .h(px(72.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Choose a brand"),
                    )
                    .child(button_pad("brand-menu-back", "Back", self.pad_label(NavAction::Back)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.brand_menu_focus = None;
                            cx.notify();
                        },
                    ))),
            )
            .child(div().h(px(12.)).flex_shrink_0())
            .child(grid)
            .child(hint_bar(
                vec![
                    hint(self.glyph_device().label(NavAction::Confirm), "Filter"),
                    hint(self.glyph_device().label(NavAction::Back), "Back"),
                ],
                None,
            ))
    }

    /// Compact dropdown menu anchored to the picker's Sort button.
    fn sort_menu(&self, cars: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let shows = self.input_device.shows_focus();
        let desc = if cars { self.car_sort_desc } else { self.track_sort_desc };
        let option_count = if cars { CarSort::ALL.len() } else { TrackSort::ALL.len() };
        let asc_ix = option_count;
        let desc_ix = option_count + 1;

        let mut list = div().flex().flex_col().gap_0p5();
        if cars {
            for (i, &opt) in CarSort::ALL.iter().enumerate() {
                let active = self.car_sort == opt;
                let row = div()
                    .id(("sort-opt", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_0p5()
                    .rounded(px(theme::RADIUS_SM))
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::active_pill())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                    })
                    .when(!active, |d| {
                        d.text_color(theme::muted())
                            .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                    })
                    .child(opt.label())
                    .when(active, |d| {
                        d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_car_sort(opt, cx)));
                list = list.child(focus_ring(row, shows && self.sort_menu_focus == i));
            }
        } else {
            for (i, &opt) in TrackSort::ALL.iter().enumerate() {
                let active = self.track_sort == opt;
                let row = div()
                    .id(("sort-opt", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_0p5()
                    .rounded(px(theme::RADIUS_SM))
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme::active_pill())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                    })
                    .when(!active, |d| {
                        d.text_color(theme::muted())
                            .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                    })
                    .child(opt.label())
                    .when(active, |d| {
                        d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_track_sort(opt, cx)));
                list = list.child(focus_ring(row, shows && self.sort_menu_focus == i));
            }
        }

        let dir_btn = |id: &'static str,
                       icon_data: &'static [u8],
                       label: &'static str,
                       active: bool,
                       target_desc: bool,
                       focus_ix: usize| {
            let btn = div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .py_1()
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .text_xs()
                .whitespace_nowrap()
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme::active_pill())
                        .border_color(theme::active_pill_border())
                        .text_color(theme::text())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |d| {
                    d.bg(theme::raised())
                        .border_color(transparent_black())
                        .text_color(theme::muted())
                        .hover(|s| s.bg(theme::overlay()).text_color(theme::text()))
                })
                .child(icons::icon(icon_data, 12.).text_color(if active {
                    theme::text()
                } else {
                    theme::muted()
                }))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_picker_sort_desc(target_desc, cx)));
            focus_ring(btn, shows && self.sort_menu_focus == focus_ix)
        };

        div()
            .id("sort-menu")
            .absolute()
            .top_full()
            .right_0()
            .mt_1()
            .w(px(232.))
            .p_1p5()
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .shadow(vec![BoxShadow {
                color: theme::shadow().into(),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list)
            .child(div().h(px(1.)).my_1p5().bg(theme::border()))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(dir_btn("sort-dir-asc", icons::CHEVRON_UP, "Ascending", !desc, false, asc_ix))
                    .child(dir_btn("sort-dir-desc", icons::CHEVRON_DOWN, "Descending", desc, true, desc_ix)),
            )
            .into_any_element()
    }

    /// Full-screen car/track picker: search, sort, brand filter and a grid of cards.
    /// Compact dropdown menu anchored to the picker's View button.
    fn view_menu(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let shows = self.input_device.shows_focus();
        let active = self.active_picker_view();
        let last_grid = match self.picker {
            Some(PickerKind::Track) => self.last_track_grid,
            _ => self.last_car_grid,
        };

        let mode_row = |id: &'static str, label: &'static str, selected: bool, focus_ix: usize, target: PickerView| {
            let row = div()
                .id(id)
                .flex()
                .items_center()
                .justify_between()
                .px_2()
                .py_0p5()
                .rounded(px(theme::RADIUS_SM))
                .text_sm()
                .cursor_pointer()
                .when(selected, |d| {
                    d.bg(theme::active_pill())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                })
                .when(!selected, |d| {
                    d.text_color(theme::muted())
                        .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
                })
                .child(label)
                .when(selected, |d| {
                    d.child(icons::icon(icons::CHECK, 13.).text_color(theme::accent()))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_picker_view(target, cx)));
            focus_ring(row, shows && self.view_menu_focus == focus_ix)
        };

        let col_btn = |id: &'static str, label: &'static str, target: PickerView, focus_ix: usize| {
            let is_active = active == target;
            let btn = div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .py_1()
                .px_2()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .text_xs()
                .whitespace_nowrap()
                .cursor_pointer()
                .when(is_active, |d| {
                    d.bg(theme::active_pill())
                        .border_color(theme::active_pill_border())
                        .text_color(theme::text())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!is_active, |d| {
                    d.bg(theme::raised())
                        .border_color(transparent_black())
                        .text_color(theme::muted())
                        .hover(|s| s.bg(theme::overlay()).text_color(theme::text()))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_picker_view(target, cx)));
            focus_ring(btn, shows && self.view_menu_focus == focus_ix)
        };

        div()
            .id("view-menu")
            .absolute()
            .top_full()
            .right_0()
            .mt_1()
            .w(px(232.))
            .p_1p5()
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .shadow(vec![BoxShadow {
                color: theme::shadow().into(),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(mode_row("view-opt-grid", "Grid", !active.is_list(), 0, last_grid))
                    .child(mode_row("view-opt-list", "List", active.is_list(), 1, PickerView::List)),
            )
            .child(div().h(px(1.)).my_1p5().bg(theme::border()))
            .child(
                div()
                    .px_1()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::faint())
                    .child("GRID COLUMNS"),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(col_btn("view-col-auto", "Auto", PickerView::GridAuto, 2))
                    .child(col_btn("view-col-3", "3", PickerView::Grid3, 3))
                    .child(col_btn("view-col-4", "4", PickerView::Grid4, 4))
                    .child(col_btn("view-col-5", "5", PickerView::Grid5, 5)),
            )
            .into_any_element()
    }

    fn picker_sheet(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let kind = self.picker.unwrap_or(PickerKind::Car);
        let cars = kind.is_car();
        if cars && self.brand_menu_focus.is_some() {
            return self.brand_menu(cx).into_any_element();
        }
        let dev = self.glyph_device();
        let (title, filter, counter, sort_label, desc) = if cars {
            let heading = match kind {
                PickerKind::GridAdd => "Add AI car to grid",
                PickerKind::GridReplace(_) => "Choose AI car",
                PickerKind::InstallCar(_) => "Choose target car",
                _ => "Choose a car",
            };
            (
                heading,
                self.car_filter.clone(),
                count_label(self.cars_view.len(), self.content.cars.len(), "cars"),
                self.car_sort.label(),
                self.car_sort_desc,
            )
        } else {
            (
                "Choose a track",
                self.track_filter.clone(),
                count_label(self.tracks_view.len(), self.content.tracks.len(), "layouts"),
                self.track_sort.label(),
                self.track_sort_desc,
            )
        };
        let issues_only = if cars { self.car_issues_only } else { self.track_issues_only };
        let len = self.picker_view().len();
        let active_view = self.active_picker_view();
        let layout = self.active_picker_layout();
        let cols = layout.cols.max(1);
        let body: gpui::AnyElement = if len == 0 {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(theme::muted())
                .child(if issues_only {
                    if cars {
                        "No cars with issues"
                    } else {
                        "No tracks with issues"
                    }
                } else {
                    "No matches"
                })
                .when(issues_only, |d| {
                    d.child(button("pick-clear-issues", "Show all").on_click(cx.listener(
                        move |this, _, _, cx| {
                            if cars {
                                this.car_issues_only = false;
                            } else {
                                this.track_issues_only = false;
                            }
                            this.refilter(cx);
                            this.picker_focus = 0;
                        },
                    )))
                })
                .into_any_element()
        } else {
            uniform_list(
                ("picker-items", active_view.id()),
                len.div_ceil(cols),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    let view = this.active_picker_view();
                    let layout = this.active_picker_layout();
                    let cols = layout.cols.max(1);
                    let len = this.picker_view().len();
                    if view.is_list() {
                        range
                            .map(|ri| {
                                div()
                                    .id(("prow", ri))
                                    .h(px(layout.row_h))
                                    .w_full()
                                    .child(this.picker_list_row(ri, cx))
                            })
                            .collect()
                    } else {
                        range
                            .map(|ri| {
                                let mut row = div().id(("prow", ri)).flex().gap_3().h(px(layout.row_h)).w_full();
                                for pos in (ri * cols..(ri + 1) * cols).take_while(|p| *p < len) {
                                    row = row.child(this.picker_card(pos, layout, cx));
                                }
                                row
                            })
                            .collect()
                    }
                }),
            )
            .track_scroll(&self.picker_scroll)
            .flex_1()
            .px_6()
            .into_any_element()
        };
        let menu_open = self.sort_menu_open || self.view_menu_open;
        let hints = if menu_open {
            vec![
                hint(dev.label(NavAction::Confirm), "Select"),
                hint(dev.label(NavAction::Back), "Close menu"),
            ]
        } else {
            let mut h = vec![
                hint(dev.label(NavAction::Confirm), "Pick"),
                hint(dev.label(NavAction::Back), "Close"),
                hint(dev.label(NavAction::Secondary), "Sort"),
            ];
            if self.connected_pad.is_some() {
                h.push(hint(dev.label(NavAction::Search), "View"));
                h.push(hint(
                    &format!("{}/{}", dev.label(NavAction::TabPrev), dev.label(NavAction::TabNext)),
                    "Page",
                ));
            } else {
                h.push(hint(dev.label(NavAction::Search), "Search"));
                h.push(hint("V", "View"));
            }
            if cars {
                h.push(hint(
                    &format!("{}/{}", dev.label(NavAction::SubPrev), dev.label(NavAction::SubNext)),
                    "Brand",
                ));
            }
            h
        };
        let issue_count = if cars {
            self.content.cars.iter().filter(|c| !c.health.is_ok()).count()
        } else {
            self.content.tracks.iter().filter(|t| !t.layout.health.is_ok()).count()
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .h(px(72.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().text_xl().font_weight(FontWeight::BOLD).child(title))
                    .child(div().w(px(320.)).flex().child(grow_input(filter)))
                    .child(div().text_sm().text_color(theme::muted()).child(counter))
                    .child(div().flex_1())
                    .when(issue_count > 0 || issues_only, |d| {
                        d.child(
                            filter_pill(
                                "pick-issues",
                                format!("Issues ({issue_count})"),
                                issues_only,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if cars {
                                    this.car_issues_only = !this.car_issues_only;
                                } else {
                                    this.track_issues_only = !this.track_issues_only;
                                }
                                this.refilter(cx);
                                this.picker_focus = 0;
                                this.picker_scroll.scroll_to_item(0, ScrollStrategy::Top);
                            })),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .child(
                                button_pad(
                                    "pick-view",
                                    format!("View: {}", active_view.label()),
                                    self.pad_label(NavAction::Search),
                                )
                                .child(icons::icon(icons::CHEVRON_DOWN, 12.).text_color(theme::muted()))
                                .when(self.view_menu_open, |d| d.border_color(theme::accent()))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_view_menu(cx))),
                            )
                            .when(self.view_menu_open, |d| {
                                d.child(deferred(self.view_menu(cx)).with_priority(1))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                button_pad(
                                    "pick-sort",
                                    format!("Sort: {sort_label}"),
                                    self.pad_label(NavAction::Secondary),
                                )
                                .child(
                                    icons::icon(
                                        if desc { icons::CHEVRON_DOWN } else { icons::CHEVRON_UP },
                                        12.,
                                    )
                                    .text_color(theme::muted()),
                                )
                                .when(self.sort_menu_open, |d| d.border_color(theme::accent()))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_sort_menu(cx))),
                            )
                            .when(self.sort_menu_open, |d| {
                                d.child(deferred(self.sort_menu(cars, cx)).with_priority(1))
                            }),
                    )
                    .when(cars, |d| {
                        d.child(
                            button_pad(
                                "pick-brand",
                                format!("Brand: {}", self.car_brand.as_deref().unwrap_or("All")),
                                self.pad_label(NavAction::SubPrev),
                            )
                            .child(icons::icon(icons::CHEVRON_DOWN, 12.).text_color(theme::muted()))
                            .on_click(cx.listener(|this, _, window, cx| this.open_brand_menu(window, cx))),
                        )
                    })
                    .child(
                        button_icon_pad("pick-close", icons::CLOSE, "Close", self.pad_label(NavAction::Back))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_menu_open = false;
                                this.view_menu_open = false;
                                this.picker = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().h(px(12.)).flex_shrink_0())
            .child(body)
            .child(hint_bar(hints, None))
            .when(menu_open, |d| {
                d.child(
                    div()
                        .id("picker-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sort_menu_open = false;
                                this.view_menu_open = false;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    /// One unified header card for a detail page: optional badge, title, subtitle, actions on the right.
    fn detail_header(badge: Option<PathBuf>, title: String, sub: String, actions: Div) -> Div {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .h(px(DETAIL_HEADER_H))
            .px_4()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .when_some(badge, |d, b| d.child(car_badge(b, 40.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_xl().font_weight(FontWeight::BOLD).truncate().child(title))
                    .when(!sub.is_empty(), |d| {
                        d.child(div().text_sm().text_color(theme::muted()).truncate().child(sub))
                    }),
            )
            .child(actions.flex().flex_shrink_0().items_center().gap_2())
    }

    /// Big preview over a horizontal strip of variants (car skins, track layouts), in one card.
    fn detail_media(geo: DetailGeometry, hero: Div, strip: Option<(String, Div)>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .min_w_0()
            .when(geo.two_col, |d| d.flex_1())
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(hero.h(px(geo.preview_h)).w_full())
            .when_some(strip, |d, (title, items)| {
                d.child(
                    div()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::muted())
                        .child(title),
                )
                .child(items)
            })
    }

    /// Right-hand info card; scrolls on its own so the row keeps the media card's height.
    fn detail_side(id: &'static str, geo: DetailGeometry) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .pb_5()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .when(geo.two_col, |d| d.w(px(geo.side_w)).flex_shrink_0().overflow_y_scroll())
    }

    fn detail_row(geo: DetailGeometry, media: Div, side: gpui::Stateful<Div>) -> Div {
        div()
            .flex()
            .gap_3()
            .when(geo.two_col, |d| d.h(px(geo.row_h)))
            .when(!geo.two_col, |d| d.flex_col())
            .child(media)
            .child(side)
    }

    /// Thumbnail in a skin/layout strip.
    fn strip_thumb(
        id: (&'static str, usize),
        image: Option<PathBuf>,
        label: String,
        selected: bool,
    ) -> gpui::Stateful<Div> {
        // GPUI 0.2.2 clips fixed-width flex labels without drawing an ellipsis.
        let label = if label.chars().count() > 17 {
            let mut s: String = label.chars().take(16).collect();
            s.truncate(s.trim_end().len());
            s.push('…');
            s
        } else {
            label
        };
        div()
            .id(id)
            .w(px(STRIP_THUMB_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_SM))
            .overflow_hidden()
            .border_1()
            .border_color(if selected { theme::accent() } else { theme::border() })
            .when(selected, |d| d.bg(theme::overlay()))
            .cursor_pointer()
            .hover(|d| d.bg(theme::raised()))
            .child(picture(image, STRIP_THUMB_W * 9. / 16.).w_full())
            .child(
                div()
                    .px_1p5()
                    .h(px(STRIP_LABEL_H))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(STRIP_THUMB_W - 16.))
                            .min_w_0()
                            .text_xs()
                            .when(!selected, |d| d.text_color(theme::muted()))
                            .truncate()
                            .child(label),
                    ),
            )
    }

    fn health_card(report: &HealthReport) -> Div {
        let has_err = report.has_errors();
        let tone = if has_err { BadgeTone::Warn } else { BadgeTone::Neutral };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(theme::RADIUS_SM))
            .bg(if has_err { theme::error_soft() } else { theme::raised() })
            .border_1()
            .border_color(if has_err { theme::error_border() } else { theme::border() })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if has_err { theme::error() } else { theme::text() })
                            .child(
                                icons::icon(icons::ALERT, 13.)
                                    .text_color(if has_err { theme::error() } else { theme::muted() }),
                            )
                            .child("MISSING ITEMS"),
                    )
                    .child(badge(report.summary(), tone)),
            )
            .children(report.issues.iter().map(|issue| {
                let is_err = issue.severity == Severity::Error;
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .text_xs()
                    .child(
                        badge(
                            issue.severity.label(),
                            if is_err { BadgeTone::Warn } else { BadgeTone::Neutral },
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(issue.item.clone()),
                            )
                            .child(
                                div()
                                    .text_color(theme::muted())
                                    .child(issue.detail.clone()),
                            ),
                    )
            }))
    }

    fn cars_page(&self, geo: DetailGeometry, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(car) = self.selected_car() else {
            return div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .child(self.sub_tabs_control(cx))
                .child(div().text_color(theme::muted()).child("No car selected"))
                .into_any_element();
        };
        let dir = car.dir.clone();
        let car_issues = self.content.cars.iter().filter(|c| !c.health.is_ok()).count();
        let actions = div()
            .child(self.sub_tabs_control(cx))
            .child(div().w(px(1.)).h(px(20.)).mx_1().bg(theme::divider()))
            .when(car_issues > 0, |d| {
                d.child(
                    filter_pill(
                        "garage-issues",
                        format!("Issues ({car_issues})"),
                        self.car_issues_only,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.car_issues_only = true;
                        this.refilter(cx);
                        this.open_picker(PickerKind::Car, window);
                        cx.notify();
                    })),
                )
            })
            .child(
                button_icon_pad(
                    "garage-change",
                    icons::SWAP,
                    "Change car",
                    self.pad_label(NavAction::Confirm),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.car_issues_only {
                        this.car_issues_only = false;
                        this.refilter(cx);
                    }
                    this.open_picker(PickerKind::Car, window);
                    cx.notify();
                })),
            )
            .child(
                button_icon_pad(
                    "open-folder",
                    icons::FOLDER,
                    "Folder",
                    self.pad_label(NavAction::Search),
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&dir))),
            )
            .when(car.has_data_acd && !car.has_data_dir, |d| {
                d.child(button("unpack", "Unpack data.acd").on_click(cx.listener(Self::unpack_acd)))
            })
            .when(car.has_data_dir, |d| {
                d.child(button("pack", "Pack data.acd").on_click(cx.listener(Self::pack_acd)))
            })
            .child(
                button_icon_pad(
                    "drive-car",
                    icons::DRIVE,
                    "Drive",
                    self.pad_label(NavAction::Back),
                )
                .on_click(cx.listener(Self::open_quick_drive)),
            );
        let sub = [car.brand.clone(), car.class.clone(), car.year.clone()]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let header = Self::detail_header(car.badge.clone(), car.name.clone(), sub, actions);

        let skin = car.skins.get(self.skin);
        let preview = skin.and_then(|s| s.preview.clone()).or(car.preview().map(|p| p.to_path_buf()));
        let strip = (!car.skins.is_empty()).then(|| {
            let title = format!(
                "SKIN {}/{} · {}",
                self.skin + 1,
                car.skins.len(),
                skin.map(|s| s.name.clone()).unwrap_or_default()
            );
            let items = div()
                .id("skin-strip")
                .flex()
                .gap_2()
                .children(car.skins.iter().enumerate().map(|(i, s)| {
                    Self::strip_thumb(("skin", i), s.preview.clone(), s.name.clone(), i == self.skin).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.skin = i;
                            cx.notify();
                        }),
                    )
                }));
            (title, h_scroller("skin-strip-edge", &self.skin_strip, theme::surface(), items))
        });
        let hero = div()
            .w_full()
            .rounded(px(theme::RADIUS_SM))
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::stage_top(), 0.),
                linear_color_stop(theme::stage_bottom(), 1.),
            ))
            .border_1()
            .border_color(theme::divider())
            .child(picture(preview, geo.preview_h).w_full());
        let media = Self::detail_media(geo, hero, strip);

        let mut side = Self::detail_side("car-side", geo);
        if !car.health.is_ok() {
            side = side.child(Self::health_card(&car.health));
        }
        if !car.specs.is_empty() {
            side = side.child(section_title("Specs")).child(
                div().grid().grid_cols(if geo.side_w >= 520. { 3 } else { 2 }).gap_2().children(
                    car.specs.iter().map(|(k, v)| stat_tile(content::spec_label(k).to_owned(), v.clone())),
                ),
            );
        }
        let mut info = div().flex().flex_col();
        for (k, v) in [("Brand", &car.brand), ("Class", &car.class), ("Year", &car.year), ("Country", &car.country), ("Author", &car.author)] {
            if let Some(v) = v.as_ref().filter(|v| !v.trim().is_empty()) {
                info = info.child(field(k, v.clone()));
            }
        }
        info = info.child(field("Folder", car.id.clone())).child(field(
            "Data",
            match (car.has_data_acd, car.has_data_dir) {
                (true, true) => "data.acd + data folder",
                (true, false) => "data.acd (packed)",
                (false, true) => "data folder (unpacked)",
                (false, false) => "missing",
            },
        ));
        side = side
            .child(section_title("Details"))
            .child(info)
            .when(!car.tags.is_empty(), |d| d.child(tag_list(&car.tags)))
            .when_some(car.description.clone(), |d, desc| {
                d.child(section_title("About")).child(div().text_sm().text_color(theme::muted()).child(desc))
            });

        div()
            .id("car-detail")
            .size_full()
            .overflow_y_scroll()
            .child(div().flex().flex_col().gap_3().p_4().child(header).child(Self::detail_row(geo, media, side)))
            .into_any_element()
    }

    /// Indices into `content.tracks` of every layout that shares the selected track's folder.
    fn sibling_layouts(&self) -> Vec<usize> {
        let Some(t) = self.selected_track() else { return Vec::new() };
        self.content.tracks.iter().enumerate().filter(|(_, e)| e.track_id == t.track_id).map(|(i, _)| i).collect()
    }

    fn tracks_page(&self, geo: DetailGeometry, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(t) = self.selected_track() else {
            return div().p_4().text_color(theme::muted()).child("No track selected").into_any_element();
        };
        let l = &t.layout;
        let dir = self.ac_root.as_ref().map(|r| r.join("content").join("tracks").join(&t.track_id));
        let track_issues = self.content.tracks.iter().filter(|e| !e.layout.health.is_ok()).count();
        let actions = div()
            .when(track_issues > 0, |d| {
                d.child(
                    filter_pill(
                        "tracks-issues",
                        format!("Issues ({track_issues})"),
                        self.track_issues_only,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.track_issues_only = true;
                        this.refilter(cx);
                        this.open_picker(PickerKind::Track, window);
                        cx.notify();
                    })),
                )
            })
            .child(
                button_icon_pad(
                    "tracks-change",
                    icons::SWAP,
                    "Change track",
                    self.pad_label(NavAction::Confirm),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.track_issues_only {
                        this.track_issues_only = false;
                        this.refilter(cx);
                    }
                    this.open_picker(PickerKind::Track, window);
                    cx.notify();
                })),
            )
            .when_some(dir, |d, dir| {
                d.child(
                    button_icon_pad(
                        "track-folder",
                        icons::FOLDER,
                        "Folder",
                        self.pad_label(NavAction::Search),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&dir))),
                )
            })
            .child(
                button_icon_pad(
                    "drive-track",
                    icons::DRIVE,
                    "Drive",
                    self.pad_label(NavAction::Back),
                )
                .on_click(cx.listener(Self::open_quick_drive)),
            );
        let place = [l.city.clone(), l.country.clone()]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let header = Self::detail_header(None, l.name.clone(), place, actions);

        let siblings = self.sibling_layouts();
        let strip = (siblings.len() > 1).then(|| {
            let at = siblings.iter().position(|&i| Some(i) == self.track).unwrap_or(0);
            let names: Vec<&str> = siblings.iter().map(|&i| self.content.tracks[i].layout.name.as_str()).collect();
            let prefix = shared_name_prefix(&names);
            let title = format!("LAYOUT {}/{} · {}", at + 1, siblings.len(), layout_short_name(&prefix, &l.name));
            let items = div()
                .id("layout-strip")
                .flex()
                .gap_2()
                .children(siblings.iter().enumerate().map(|(pos, &ix)| {
                    let e = &self.content.tracks[ix];
                    let label = layout_short_name(&prefix, &e.layout.name);
                    Self::strip_thumb(("layout", pos), e.layout.preview.clone(), label, Some(ix) == self.track).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.track = Some(ix);
                            cx.notify();
                        }),
                    )
                }));
            (title, h_scroller("layout-strip-edge", &self.layout_strip, theme::surface(), items))
        });
        // Kunos track previews are ~355x200, so the vector racing line is the hero and the
        // photo sits in the info card near its native size.
        let hero = div()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS_SM))
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::stage_top(), 0.),
                linear_color_stop(theme::stage_bottom(), 1.),
            ))
            .border_1()
            .border_color(theme::divider())
            .child(track_map(l.racing_line.clone(), l.outline.clone(), geo.preview_h - 24.));
        let media = Self::detail_media(geo, hero, strip);
        let photo_h = ((geo.side_w - CARD_CHROME) * 9. / 16.).min(TRACK_PHOTO_MAX_H);

        let mut tiles = div().grid().grid_cols(2).gap_2();
        if let Some(len) = l.length.as_deref().map(format_track_length).filter(|s| !s.is_empty()) {
            tiles = tiles.child(stat_tile("Length", len));
        }
        if let Some(p) = l.pitboxes {
            tiles = tiles.child(stat_tile("Pit boxes", p.to_string()));
        }
        let mut info = div().flex().flex_col().gap_1();
        for (k, v) in [("Country", &l.country), ("City", &l.city)] {
            if let Some(v) = v.as_ref().filter(|v| !v.trim().is_empty()) {
                info = info.child(field(k, v.clone()));
            }
        }
        info = info.child(field("Folder", t.key()));
        let side = Self::detail_side("track-side", geo)
            .when(!l.health.is_ok(), |d| d.child(Self::health_card(&l.health)))
            .child(picture(l.preview.clone(), photo_h).w_full())
            .child(tiles)
            .child(section_title("Details"))
            .child(info)
            .when(!l.tags.is_empty(), |d| d.child(tag_list(&l.tags)))
            .when_some(l.description.clone(), |d, desc| {
                d.child(section_title("About")).child(div().text_sm().text_color(theme::muted()).child(desc))
            });

        div()
            .id("track-detail")
            .size_full()
            .overflow_y_scroll()
            .child(div().flex().flex_col().gap_3().p_4().child(header).child(Self::detail_row(geo, media, side)))
            .into_any_element()
    }

    /// `text_w`: pixel width for wrapping text in the page column (see [`text_w`]).
    fn install_page(&self, text_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let dest = self
            .ac_root
            .as_ref()
            .map(|r| format!("Installs into {}", shorten_path(r)))
            .unwrap_or_else(|| "Set the Assetto Corsa folder in Settings first.".into());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Mods"))
                            .child(self.sub_tabs_control(cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child("Drop archives anywhere in the window or pick files: cars, tracks, skins, PP filters, apps, weather, sounds"),
                    ),
            );

        let can_pick = !self.busy && self.ac_root.is_some();
        let queued = self.install_queue.len();
        let pick_card = panel()
            .id("install-drop-zone")
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style
                    .border_color(theme::accent())
                    .bg(theme::accent_soft())
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(40.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::raised())
                            .border_1()
                            .border_color(theme::border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::UPLOAD, 18.).text_color(theme::accent())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Drop mod archive or choose a file"),
                                    )
                                    .when(queued > 0, |d| {
                                        d.child(badge(
                                            format!("{queued} more queued"),
                                            BadgeTone::Neutral,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .w(px((text_w - 84.).max(220.)))
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(
                                        "Supports .zip, .7z, .rar and standalone PP filter .ini files. Detects cars, tracks, skins, PP filters, Python/Lua apps, Pure/Sol/weather packages, and sound mods.",
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(text_w - PANEL_INSET))
                    .text_xs()
                    .text_color(theme::faint())
                    .child(dest),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(if can_pick {
                        primary_button_icon("choose-zip", icons::UPLOAD, "Choose archive…", None)
                            .on_click(cx.listener(Self::choose_archive))
                    } else {
                        primary_button_disabled("choose-zip", "Choose archive…")
                    })
                    .when(queued > 0 && !self.busy, |d| {
                        d.child(button("clear-install-queue", "Clear queue").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.install_queue.clear();
                                cx.notify();
                            }),
                        ))
                    }),
            );

        let mut page = div()
            .flex()
            .flex_col()
            .gap_4()
            .px_4()
            .py_4()
            .w_full()
            .max_w(px(INSTALL_MAX_W + 32.))
            .mx_auto()
            .child(header)
            .child(pick_card);

        if let Some(state) = &self.install {
            let name = state
                .archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let unresolved = state.items.iter().any(|i| i.needs_car);
            let mut list = group_card()
                .child(group_header(
                    format!("Found {}", state.items.len()),
                    Some(name.into()),
                ))
                .child(
                    div()
                        .px_4()
                        .py_2()
                        .border_b_1()
                        .border_color(theme::divider())
                        .child(
                            div()
                                .w(px(text_w - PANEL_INSET))
                                .text_xs()
                                .text_color(theme::faint())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_middle()
                                .child(state.archive.display().to_string()),
                        ),
                );
            for (idx, item) in state.items.iter().enumerate() {
                let can_pick_car = matches!(item.kind, install::Kind::Skin | install::Kind::Sound)
                    && (item.needs_car || item.target_car.is_some());
                let car_btn_label = if let Some(car_id) = &item.target_car {
                    format!("Car: {car_id}")
                } else {
                    "Choose car…".to_string()
                };
                list = list.child(
                    div()
                        .px_4()
                        .py_2p5()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_sm()
                        .when(idx + 1 < state.items.len(), |d| {
                            d.border_b_1().border_color(theme::divider())
                        })
                        .child(badge(item.kind.label(), BadgeTone::Neutral))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .w(px((text_w - 360.).max(160.)))
                                        .truncate()
                                        .child(item.id.clone()),
                                )
                                .when_some(item.detail.clone(), |d, detail| {
                                    d.child(
                                        div()
                                            .w(px((text_w - 360.).max(160.)))
                                            .text_xs()
                                            .text_color(if item.needs_car {
                                                theme::error()
                                            } else {
                                                theme::muted()
                                            })
                                            .truncate()
                                            .child(detail),
                                    )
                                }),
                        )
                        .when(can_pick_car && !self.content.cars.is_empty(), |d| {
                            d.child(button(("install-pick-car", idx), car_btn_label).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.open_picker(PickerKind::InstallCar(idx), window);
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(if item.needs_car {
                            badge("Pick a car", BadgeTone::Warn)
                        } else if item.exists {
                            badge("Update · overwrites", BadgeTone::Warn)
                        } else {
                            badge("New", BadgeTone::Ok)
                        }),
                );
            }
            page = page.child(list).child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(if self.busy {
                        primary_button_disabled("install", "Installing…")
                    } else if unresolved {
                        primary_button_disabled("install", "Choose target car first")
                    } else {
                        primary_button_icon("install", icons::DOWNLOAD, "Install", None)
                            .on_click(cx.listener(Self::do_install))
                    })
                    .when(!self.busy, |d| {
                        let cancel_label = if queued > 0 { "Skip" } else { "Cancel" };
                        d.child(button("cancel-install", cancel_label).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.install = None;
                                this.preview_next_queued(cx);
                                cx.notify();
                            },
                        )))
                    }),
            );
        }
        div()
            .id("install")
            .size_full()
            .overflow_y_scroll()
            .child(page)
    }

    fn settings_page(&self, text_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        const LABEL_W: f32 = 176.;
        let label = |text: &'static str| {
            div()
                .w(px(LABEL_W))
                .flex_shrink_0()
                .text_sm()
                .text_color(theme::muted())
                .child(text)
        };
        let row = |text: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(label(text))
                .child(control)
        };
        // Label above value so long paths keep both prefix and trailing filename readable.
        let info = |text: &'static str, value: String| {
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .w_full()
                .child(div().text_xs().text_color(theme::faint()).child(text))
                .child(
                    div()
                        .w(px(text_w - PANEL_INSET))
                        .text_sm()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_middle()
                        .child(value),
                )
        };
        let hint_line = |text: &'static str| {
            div()
                .w(px(text_w - PANEL_INSET))
                .pl(px(LABEL_W + 12.))
                .text_xs()
                .text_color(theme::faint())
                .child(text)
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Settings"))
                            .child(self.sub_tabs_control(cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child("Application paths, Proton, Discord, and diagnostics"),
                    ),
            );

        let race_ini = self
            .ac_root
            .as_ref()
            .and_then(|r| paths::race_ini_path(r))
            .map(|p| shorten_path(&p))
            .unwrap_or_else(|| "not found (on Linux: run AC from Steam once)".into());

        let game = group_card()
            .child(group_header("Game & Proton", None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(row(
                        "Assetto Corsa folder",
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(grow_input(self.in_root.clone()))
                            .child(
                                button_icon("browse-root", icons::FOLDER, "Browse…")
                                    .on_click(cx.listener(Self::browse_root)),
                            )
                            .child(
                                button("detect-root", "Auto-detect")
                                    .on_click(cx.listener(Self::detect_root)),
                            )
                            .into_any_element(),
                    ))
                    .when(!cfg!(windows), |d| {
                        let use_sdl = self.settings.proton_input.use_sdl;
                        let emulate = self.settings.proton_input.emulate_steam_input;
                        d.child(row(
                            "Proton script",
                            grow_input(self.in_proton.clone()).into_any_element(),
                        ))
                        .child(hint_line(
                            "Leave empty to use the last Proton recorded in the prefix (shown below).",
                        ))
                        .child(row(
                            "Controller input",
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    check_pill("proton-use-sdl", "Use SDL", use_sdl).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.settings.proton_input.use_sdl =
                                                !this.settings.proton_input.use_sdl;
                                            cx.notify();
                                        }),
                                    ),
                                )
                                .child(
                                    check_pill(
                                        "proton-emulate-steam-input",
                                        "Emulate Steam Input",
                                        use_sdl && emulate,
                                    )
                                    .when(!use_sdl, |c| c.opacity(0.45))
                                    .when(use_sdl, |c| {
                                        c.on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.proton_input.emulate_steam_input =
                                                !this.settings.proton_input.emulate_steam_input;
                                            cx.notify();
                                        }))
                                    }),
                                )
                                .into_any_element(),
                        ))
                        .child(hint_line(
                            "Sets PROTON_USE_SDL and PROTON_EMULATE_STEAMINPUT when SDL2 is available. Explicit env vars override these.",
                        ))
                    }),
            );

        let driver = group_card()
            .child(group_header("Driver", None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(row(
                        "Name",
                        div()
                            .w(px(280.))
                            .child(self.in_driver.clone())
                            .into_any_element(),
                    ))
                    .child(row(
                        "Nationality",
                        div()
                            .w(px(80.))
                            .child(self.in_nation.clone())
                            .into_any_element(),
                    ))
                    .child(hint_line("Three-letter code, for example ITA, GBR or JOR.")),
            );

        let discord_on = self.settings.discord_rpc;
        let discord_panel = group_card()
            .child(group_header("Discord", None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(row(
                        "Rich Presence",
                        segmented(vec![
                            chip("settings-discord-on", "Enabled", discord_on).on_click(cx.listener(|this, _, _, cx| {
                                this.settings.discord_rpc = true;
                                this.settings.discord_app_id = this.in_discord_app_id.read(cx).text().trim().to_owned();
                                this.discord.configure(true, this.settings.discord_app_id.clone());
                                cx.notify();
                            })),
                            chip("settings-discord-off", "Disabled", !discord_on).on_click(cx.listener(|this, _, _, cx| {
                                this.settings.discord_rpc = false;
                                this.settings.discord_app_id = this.in_discord_app_id.read(cx).text().trim().to_owned();
                                this.discord.configure(false, this.settings.discord_app_id.clone());
                                cx.notify();
                            })),
                        ])
                        .into_any_element(),
                    ))
                    .child(row(
                        "Application ID",
                        div()
                            .w(px(280.))
                            .child(self.in_discord_app_id.clone())
                            .into_any_element(),
                    ))
                    .child(hint_line("Optional. Shows your car, track or online server in Discord via local IPC. Create an app at discord.com/developers/applications and paste its Application ID.")),
            );

        let downloads = group_card()
            .child(group_header("Browser downloads", Some(self.download_usage.clone().into())))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(div().text_xs().text_color(theme::muted()).child("Download directory (empty = default cache)"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(grow_input(self.in_download_dir.clone()))
                            .child(
                                button_icon("browse-download-directory", icons::FOLDER, "Browse…")
                                    .on_click(cx.listener(Self::browse_download_directory)),
                            )
                            .child(
                                button("save-download-directory", "Save folder")
                                    .when(!self.download_working, |d| d.on_click(cx.listener(Self::save_download_directory)))
                                    .when(self.download_working, |d| d.opacity(0.5)),
                            ),
                    )
                    .child(info("Current download directory", shorten_path(&download_base_dir(self.settings.download_dir.as_deref()))))
                    .child(
                        div()
                            .w(px(text_w - PANEL_INSET))
                            .text_xs()
                            .text_color(theme::faint())
                            .child("Folder changes apply to new downloads only. Existing archives are not moved. Size and cleanup cover cm-rs archive downloads (.zip, .7z, .rar) only; active downloads are skipped."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                button_icon("refresh-download-size", icons::REFRESH, "Refresh")
                                    .when(!self.download_working, |d| d.on_click(cx.listener(|this, _, _, cx| this.refresh_download_usage(cx))))
                                    .when(self.download_working, |d| d.opacity(0.5)),
                            )
                            .child(
                                danger_button("clear-downloads", "Clear archives…", self.clear_download_confirm.is_some())
                                    .when(!self.download_working && !self.busy, |d| d.on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_download_confirm = Some(download_base_dir(this.settings.download_dir.as_deref()));
                                        cx.notify();
                                    })))
                                    .when(self.download_working || self.busy, |d| d.opacity(0.5)),
                            ),
                    )
                    .when_some(self.clear_download_confirm.as_ref(), |d, path| {
                        d.child(
                            div()
                                .p_3()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::error_soft())
                                .border_1()
                                .border_color(theme::error_border())
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(text_w - PANEL_INSET - 24.))
                                        .text_xs()
                                        .text_color(theme::error())
                                        .child(format!("Permanently delete the downloaded .zip, .7z and .rar archives in {}? Installed cars, tracks and other mods will NOT be deleted. Unrelated files and active downloads are kept. This cannot be undone.", path.display())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            danger_button("confirm-clear-downloads", "Delete downloaded archives", true)
                                                .when(!self.download_working && !self.busy, |d| d.on_click(cx.listener(|this, _, _, cx| this.run_download_maintenance(true, cx)))),
                                        )
                                        .child(button("cancel-clear-downloads", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_download_confirm = None;
                                            cx.notify();
                                        }))),
                                ),
                        )
                    }),
            );

        let doctor_panel = {
            let can_run = self.ac_root.is_some() && !self.doctor_busy;
            let can_mutate = can_run && !self.busy;
            let has_missing_fonts = self
                .doctor_report
                .as_ref()
                .is_some_and(|r| !r.missing_ac_fonts.is_empty());
            let installed_csp = self
                .doctor_report
                .as_ref()
                .and_then(|r| r.csp_version.as_ref().map(|v| (v.clone(), r.csp_build)))
                .or_else(|| self.csp_installed.clone());
            let installed_badge = match &installed_csp {
                Some((v, Some(b))) => (format!("CSP {v} (b{b})"), BadgeTone::Ok),
                Some((v, None)) => (format!("CSP {v}"), BadgeTone::Ok),
                None => ("No CSP".to_owned(), BadgeTone::Neutral),
            };
            let (summary_text, summary_tone) = match &self.doctor_report {
                _ if self.doctor_busy => ("Working…".to_owned(), BadgeTone::Neutral),
                Some(r) => {
                    let (_, warn, fail) = r.counts();
                    let tone = if fail > 0 || warn > 0 {
                        BadgeTone::Warn
                    } else {
                        BadgeTone::Ok
                    };
                    (r.summary(), tone)
                }
                None => ("Not checked yet".to_owned(), BadgeTone::Neutral),
            };
            let fetch_label = if self.csp_manifest_busy {
                "Fetching versions…"
            } else if self.csp_manifest.is_some() {
                "Refresh versions"
            } else {
                "Fetch CSP versions"
            };
            let inner_w = text_w - PANEL_INSET;

            let mut body = div()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .w(px(inner_w))
                        .text_xs()
                        .text_color(theme::muted())
                        .child(
                            "Checks Steam, Proton prefix, fonts, dwrite.dll, and the dbghelp.dll proxy. Fetch official CSP releases from acstuff.club, install any version online or from a local archive, and roll back cleanly without touching user scripts.",
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            button_icon(
                                "doctor-run",
                                icons::WRENCH,
                                if self.doctor_busy { "Working…" } else { "Run check" },
                            )
                            .when(can_run, |d| d.on_click(cx.listener(Self::run_doctor)))
                            .when(!can_run, |d| d.opacity(0.5)),
                        )
                        .child(
                            button_icon("doctor-fetch-csp", icons::REFRESH, fetch_label)
                                .when(!self.csp_manifest_busy, |d| {
                                    d.on_click(cx.listener(Self::fetch_csp_manifest))
                                })
                                .when(self.csp_manifest_busy, |d| d.opacity(0.5)),
                        )
                        .when(has_missing_fonts, |d| {
                            d.child(
                                button("doctor-install-fonts", "Install AC fonts")
                                    .when(can_run, |b| {
                                        b.on_click(cx.listener(Self::install_doctor_fonts))
                                    })
                                    .when(!can_run, |b| b.opacity(0.5)),
                            )
                        })
                        .child(
                            button_icon("doctor-install-csp", icons::UPLOAD, "Local archive…")
                                .when(can_mutate, |d| {
                                    d.on_click(cx.listener(Self::install_csp_from_archive))
                                })
                                .when(!can_mutate, |d| d.opacity(0.5)),
                        )
                        .child(
                            button_icon("doctor-open-csp", icons::EXTERNAL_LINK, "acstuff.club")
                                .on_click(cx.listener(Self::open_csp_page)),
                        ),
                );

            // Live progress banner while downloading / installing / rolling back.
            if let Some(activity) = &self.csp_activity {
                let (msg, frac) = match activity {
                    CspActivity::Downloading {
                        version,
                        downloaded,
                        total,
                    } => match total {
                        Some(t) if *t > 0 => {
                            let pct = ((*downloaded as f64 / *t as f64).clamp(0.0, 1.0) * 100.0)
                                .round() as u32;
                            (
                                format!(
                                    "Downloading CSP v{version}… {} / {} ({pct}%)",
                                    fmt_bytes(*downloaded),
                                    fmt_bytes(*t)
                                ),
                                Some((*downloaded as f32 / *t as f32).clamp(0.0, 1.0)),
                            )
                        }
                        _ => (
                            format!("Downloading CSP v{version}… {}", fmt_bytes(*downloaded)),
                            None,
                        ),
                    },
                    CspActivity::Message(m) => (m.clone(), None),
                };
                body = body.child(
                    div()
                        .p_3()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::input_bg())
                        .border_1()
                        .border_color(theme::border())
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .w(px(inner_w - 24.))
                                .text_xs()
                                .text_color(theme::text())
                                .child(msg),
                        )
                        .when_some(frac, |d, f| {
                            let bar_w = (inner_w - 24.).max(120.);
                            d.child(
                                div()
                                    .w(px(bar_w))
                                    .h(px(5.))
                                    .rounded(px(3.))
                                    .bg(theme::overlay())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w(px((bar_w * f).max(4.)))
                                            .h_full()
                                            .bg(theme::accent()),
                                    ),
                            )
                        }),
                );
            }

            // Proton & CSP health checks.
            if let Some(report) = &self.doctor_report {
                let mut list = div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::divider());
                for c in &report.checks {
                    let (badge_lbl, badge_tone) = match c.status {
                        CheckStatus::Ok => ("OK", BadgeTone::Ok),
                        CheckStatus::Warn => ("WARN", BadgeTone::Warn),
                        CheckStatus::Fail => ("FAIL", BadgeTone::Warn),
                    };
                    let mut row_el = div().flex().flex_col().gap_0p5().py_0p5().child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .flex()
                                    .child(badge(badge_lbl, badge_tone)),
                            )
                            .child(
                                div()
                                    .w(px(190.))
                                    .flex_shrink_0()
                                    .text_sm()
                                    .text_color(theme::text())
                                    .child(c.label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_middle()
                                    .child(c.detail.clone()),
                            ),
                    );
                    if let Some(hint_text) = &c.fix_hint {
                        row_el = row_el.child(
                            div()
                                .pl(px(62.))
                                .w(px(inner_w))
                                .text_xs()
                                .text_color(theme::faint())
                                .child(hint_text.clone()),
                        );
                    }
                    list = list.child(row_el);
                }
                body = body.child(list);
            }

            // Online CSP Releases section.
            if self.csp_manifest.is_some() || self.csp_manifest_error.is_some() {
                let mut rel_section = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::divider());

                let rel_meta = match &self.csp_manifest {
                    Some(m) => format!(
                        "{} releases · updated {}",
                        m.releases.len(),
                        fmt_relative_age(m.fetched_at)
                    ),
                    None => "Offline or fetch failed".to_owned(),
                };
                rel_section = rel_section.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::muted())
                                        .child("ONLINE CSP RELEASES"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::faint())
                                        .child(rel_meta),
                                ),
                        )
                        .when_some(self.csp_manifest.as_ref().filter(|m| m.releases.len() > 6), |d, m| {
                            let toggle_lbl = if self.csp_show_all_releases {
                                "Show recent".to_owned()
                            } else {
                                format!("Show all ({})", m.releases.len())
                            };
                            d.child(
                                button("doctor-toggle-all-csp", toggle_lbl).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.csp_show_all_releases = !this.csp_show_all_releases;
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                );

                if let Some(err) = &self.csp_manifest_error {
                    rel_section = rel_section.child(
                        div()
                            .p_2p5()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::error_soft())
                            .border_1()
                            .border_color(theme::error_border())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .w(px((inner_w - 130.).max(180.)))
                                    .text_xs()
                                    .text_color(theme::error())
                                    .child(format!("Couldn't fetch CSP manifest: {err}")),
                            )
                            .child(
                                button("doctor-retry-manifest", "Retry")
                                    .when(!self.csp_manifest_busy, |d| {
                                        d.on_click(cx.listener(Self::fetch_csp_manifest))
                                    }),
                            ),
                    );
                }

                if let Some(manifest) = &self.csp_manifest {
                    let visible_limit = if self.csp_show_all_releases {
                        manifest.releases.len()
                    } else {
                        6
                    };
                    let mut rows_box = div().flex().flex_col();
                    for (idx, rel) in manifest.releases.iter().take(visible_limit).enumerate() {
                        let is_installed = installed_csp
                            .as_ref()
                            .is_some_and(|(v, _)| v == &rel.version);
                        let is_cached = self.csp_cached_versions.contains(&rel.version);
                        let tag_tone = match rel.tag {
                            ReleaseTag::Recommended | ReleaseTag::Tested => BadgeTone::Ok,
                            ReleaseTag::Buggy | ReleaseTag::NotRecommended => BadgeTone::Warn,
                            _ => BadgeTone::Neutral,
                        };
                        let ver_for_notes = rel.version.clone();
                        let ver_for_install = rel.version.clone();
                        let expected_size = rel.size_bytes;
                        let is_expanded =
                            self.csp_expanded_info.as_deref() == Some(rel.version.as_str());
                        let is_loading_notes =
                            self.csp_info_loading.as_deref() == Some(rel.version.as_str());

                        let mut badges_row = div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .w(px(74.))
                                    .flex_shrink_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(format!("v{}", rel.version)),
                            )
                            .when(is_installed, |d| d.child(badge("Installed", BadgeTone::Ok)))
                            .when(rel.is_recommended, |d| {
                                d.child(badge("Recommended", BadgeTone::Ok))
                            })
                            .when(rel.is_latest && !rel.is_recommended, |d| {
                                d.child(badge("Latest", BadgeTone::Accent))
                            })
                            .when(!rel.is_recommended, |d| {
                                d.child(badge(rel.tag.label().to_owned(), tag_tone))
                            })
                            .when(is_cached, |d| d.child(badge("Cached", BadgeTone::Neutral)));

                        if !rel.size_text.is_empty() {
                            badges_row = badges_row.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .child(rel.size_text.clone()),
                            );
                        }

                        let install_lbl = if is_installed {
                            "Reinstall"
                        } else if is_cached {
                            "Install"
                        } else {
                            "Download & install"
                        };

                        let mut row_wrap = div()
                            .py_2()
                            .when(idx > 0, |d| d.border_t_1().border_color(theme::divider()))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(badges_row))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .flex_shrink_0()
                                            .child(
                                                button(
                                                    SharedString::from(format!(
                                                        "csp-notes-{}",
                                                        rel.version
                                                    )),
                                                    if is_expanded { "Hide notes" } else { "Notes" },
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_csp_release_notes(
                                                        ver_for_notes.clone(),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                button_icon(
                                                    SharedString::from(format!(
                                                        "csp-install-{}",
                                                        rel.version
                                                    )),
                                                    icons::DOWNLOAD,
                                                    install_lbl,
                                                )
                                                .when(can_mutate, |d| {
                                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                                        this.install_csp_version(
                                                            ver_for_install.clone(),
                                                            expected_size,
                                                            cx,
                                                        );
                                                    }))
                                                })
                                                .when(!can_mutate, |d| d.opacity(0.5)),
                                            ),
                                    ),
                            );

                        if is_expanded {
                            let notes_w = (inner_w - 24.).max(200.);
                            let mut notes_box = div()
                                .p_3()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::input_bg())
                                .border_1()
                                .border_color(theme::border())
                                .flex()
                                .flex_col()
                                .gap_1();
                            if is_loading_notes {
                                notes_box = notes_box.child(
                                    div()
                                        .w(px(notes_w))
                                        .text_xs()
                                        .text_color(theme::muted())
                                        .child("Loading release notes…"),
                                );
                            } else if let Some(info) = self.csp_info_cache.get(&rel.version) {
                                if let Some(build) = info.build {
                                    notes_box = notes_box.child(
                                        div()
                                            .w(px(notes_w))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .child(format!("Build {build}")),
                                    );
                                }
                                if info.changelog.is_empty() {
                                    notes_box = notes_box.child(
                                        div()
                                            .w(px(notes_w))
                                            .text_xs()
                                            .text_color(theme::faint())
                                            .child("No changelog entries listed for this build."),
                                    );
                                } else {
                                    const MAX_NOTES: usize = 10;
                                    for line in info.changelog.iter().take(MAX_NOTES) {
                                        notes_box = notes_box.child(
                                            div()
                                                .w(px(notes_w))
                                                .text_xs()
                                                .text_color(theme::muted())
                                                .child(line.clone()),
                                        );
                                    }
                                    if info.changelog.len() > MAX_NOTES {
                                        notes_box = notes_box.child(
                                            div()
                                                .w(px(notes_w))
                                                .text_xs()
                                                .text_color(theme::faint())
                                                .child(format!(
                                                    "… and {} more changes on acstuff.club/patch",
                                                    info.changelog.len() - MAX_NOTES
                                                )),
                                        );
                                    }
                                }
                            }
                            row_wrap = row_wrap.child(notes_box);
                        }

                        rows_box = rows_box.child(row_wrap);
                    }
                    rel_section = rel_section.child(rows_box);
                }

                body = body.child(rel_section);
            }

            // Rollback snapshots section.
            if !self.csp_backups.is_empty() {
                let total_backup_bytes: u64 =
                    self.csp_backups.iter().map(|b| b.size_bytes).sum();
                let mut backups_section = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::divider())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::muted())
                                            .child("ROLLBACK SNAPSHOTS"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::faint())
                                            .child(format!(
                                                "{} snapshot{} · {}",
                                                self.csp_backups.len(),
                                                if self.csp_backups.len() == 1 { "" } else { "s" },
                                                fmt_bytes(total_backup_bytes)
                                            )),
                                    ),
                            )
                            .child(
                                danger_button(
                                    "doctor-clear-backups",
                                    "Clear backups",
                                    self.csp_clear_backups_confirm,
                                )
                                .when(can_mutate, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.csp_rollback_confirm = None;
                                        this.csp_clear_backups_confirm =
                                            !this.csp_clear_backups_confirm;
                                        cx.notify();
                                    }))
                                })
                                .when(!can_mutate, |d| d.opacity(0.5)),
                            ),
                    );

                if self.csp_clear_backups_confirm {
                    backups_section = backups_section.child(
                        div()
                            .p_3()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::error_soft())
                            .border_1()
                            .border_color(theme::error_border())
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(inner_w - 24.))
                                    .text_xs()
                                    .text_color(theme::error())
                                    .child(format!(
                                        "Delete all {} CSP rollback snapshot{} ({})? Your currently installed CSP files will not be modified.",
                                        self.csp_backups.len(),
                                        if self.csp_backups.len() == 1 { "" } else { "s" },
                                        fmt_bytes(total_backup_bytes)
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        danger_button(
                                            "confirm-clear-csp-backups",
                                            "Delete snapshots",
                                            true,
                                        )
                                        .when(can_mutate, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_csp_backups(cx);
                                            }))
                                        }),
                                    )
                                    .child(button("cancel-clear-csp-backups", "Cancel").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.csp_clear_backups_confirm = false;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    );
                }

                for (idx, snap) in self.csp_backups.iter().enumerate() {
                    let snap_id = snap.id.clone();
                    let snap_id_confirm = snap.id.clone();
                    let confirming = self.csp_rollback_confirm.as_deref() == Some(snap.id.as_str());
                    let before_ver = snap
                        .installed_version
                        .as_deref()
                        .map(|v| format!("before v{v}"))
                        .unwrap_or_else(|| "before CSP install".into());
                    let detail = format!(
                        "Saved {before_ver} · {} · {} · {} backed up, {} added",
                        fmt_relative_age(snap.created_at),
                        fmt_bytes(snap.size_bytes),
                        snap.backed_up_files.len(),
                        snap.added_files.len()
                    );
                    let steps_note = if idx > 0 {
                        format!(" Applies {} snapshots in reverse order.", idx + 1)
                    } else {
                        String::new()
                    };

                    let mut snap_row = div()
                        .py_2()
                        .when(idx > 0, |d| d.border_t_1().border_color(theme::divider()))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(snap.restore_label()),
                                        )
                                        .child(
                                            div()
                                                .w(px((inner_w - 150.).max(220.)))
                                                .text_xs()
                                                .text_color(theme::muted())
                                                .child(detail),
                                        ),
                                )
                                .child(
                                    button_icon(
                                        SharedString::from(format!("csp-rollback-{}", snap.id)),
                                        icons::ROTATE_CCW,
                                        "Roll back",
                                    )
                                    .when(can_mutate, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            this.csp_clear_backups_confirm = false;
                                            if this.csp_rollback_confirm.as_deref()
                                                == Some(snap_id.as_str())
                                            {
                                                this.csp_rollback_confirm = None;
                                            } else {
                                                this.csp_rollback_confirm = Some(snap_id.clone());
                                            }
                                            cx.notify();
                                        }))
                                    })
                                    .when(!can_mutate, |d| d.opacity(0.5)),
                                ),
                        );

                    if confirming {
                        snap_row = snap_row.child(
                            div()
                                .p_3()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::error_soft())
                                .border_1()
                                .border_color(theme::error_border())
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(inner_w - 24.))
                                        .text_xs()
                                        .text_color(theme::error())
                                        .child(format!(
                                            "Roll back to {}? Restores backed-up CSP files and removes files added since this snapshot. Custom user scripts and mods in extension/ are preserved.{steps_note}",
                                            snap.restore_label()
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            danger_button(
                                                SharedString::from(format!(
                                                    "confirm-csp-rollback-{}",
                                                    snap.id
                                                )),
                                                "Confirm rollback",
                                                true,
                                            )
                                            .when(can_mutate, |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.rollback_csp_snapshot(
                                                        snap_id_confirm.clone(),
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        )
                                        .child(
                                            button(
                                                SharedString::from(format!(
                                                    "cancel-csp-rollback-{}",
                                                    snap.id
                                                )),
                                                "Cancel",
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.csp_rollback_confirm = None;
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        );
                    }

                    backups_section = backups_section.child(snap_row);
                }

                body = body.child(backups_section);
            }

            group_card()
                .child(
                    div()
                        .px_4()
                        .py_2()
                        .border_b_1()
                        .border_color(theme::divider())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::muted())
                                .child("PROTON & CSP DOCTOR"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(badge(installed_badge.0, installed_badge.1))
                                .child(badge(summary_text, summary_tone)),
                        ),
                )
                .child(body)
        };

        let detected = group_card()
            .child(group_header("Detected paths", None))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(info("race.ini", race_ini))
                    .when(!cfg!(windows), |d| {
                        let proton = self
                            .ac_root
                            .as_ref()
                            .and_then(|r| launch::find_proton(r))
                            .map(|p| shorten_path(&p))
                            .unwrap_or_else(|| "none found".into());
                        d.child(info("Proton", proton))
                    })
                    .child(info(
                        "Settings file",
                        ac_core::settings::path()
                            .map(|p| shorten_path(&p))
                            .unwrap_or_default(),
                    )),
            );

        div().id("settings").size_full().overflow_y_scroll().child(
            settings_column()
                .flex()
                .flex_col()
                .gap_4()
                .py_4()
                .child(header)
                .child(game)
                .child(driver)
                .child(discord_panel)
                .child(downloads)
                .child(doctor_panel)
                .child(detected),
        )
    }
}

impl Render for CmApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp_w = f32::from(window.viewport_size().width);
        if self.picker.is_some() {
            self.picker_viewport_w = vp_w;
        }
        let main_w = vp_w - SIDEBAR_W;
        let page: gpui::AnyElement = if self.loading && self.page != Page::Browser {
            div()
                .p_4()
                .text_color(theme::muted())
                .child("Loading content…")
                .into_any_element()
        } else {
            match self.page {
                Page::QuickDrive => {
                    let vp = window.viewport_size();
                    let (car_h, track_h) = drive_geometry(f32::from(vp.width), f32::from(vp.height));
                    self.quick_drive_page(car_h, track_h, cx).into_any_element()
                }
                Page::Presets => self.presets_page(cx).into_any_element(),
                Page::Setups => match &self.setups_view {
                    Some(view) => div().size_full().child(view.clone()).into_any_element(),
                    None => div()
                        .p_4()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Set your Assetto Corsa folder in Settings to manage car setups.")
                        .into_any_element(),
                },
                Page::Cars => {
                    let vp = window.viewport_size();
                    let strip = self.selected_car().is_some_and(|c| !c.skins.is_empty());
                    let geo = detail_geometry(f32::from(vp.width), f32::from(vp.height), strip);
                    self.cars_page(geo, cx).into_any_element()
                }
                Page::Tracks => {
                    let vp = window.viewport_size();
                    let strip = self.sibling_layouts().len() > 1;
                    let geo = detail_geometry(f32::from(vp.width), f32::from(vp.height), strip);
                    self.tracks_page(geo, cx).into_any_element()
                }
                Page::Career | Page::SpecialEvents => div().size_full().children(self.events.clone()).into_any_element(),
                Page::Install => self
                    .install_page(text_w(main_w, INSTALL_MAX_W), cx)
                    .into_any_element(),
                Page::InstalledMods => {
                    if let Some(mods_view) = &self.mods_view {
                        div().size_full().child(mods_view.clone()).into_any_element()
                    } else {
                        div()
                            .p_4()
                            .text_sm()
                            .text_color(theme::muted())
                            .child("Set your Assetto Corsa folder in Settings to manage installed mods.")
                            .into_any_element()
                    }
                }
                Page::Apps => {
                    if let Some(apps_view) = &self.apps_view {
                        div().size_full().child(apps_view.clone()).into_any_element()
                    } else {
                        div()
                            .p_4()
                            .text_sm()
                            .text_color(theme::muted())
                            .child("Set your Assetto Corsa folder in Settings to manage Python and Lua apps.")
                            .into_any_element()
                    }
                }
                Page::Browser => div()
                    .size_full()
                    .children(self.browser.clone())
                    .into_any_element(),
                Page::Game => self
                    .game_page(text_w(main_w, SETTINGS_MAX_W), cx)
                    .into_any_element(),
                Page::Csp => match &self.csp_view {
                    Some(view) => div().size_full().child(view.clone()).into_any_element(),
                    None => div()
                        .p_4()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Set your Assetto Corsa folder in Settings to configure Custom Shaders Patch.")
                        .into_any_element(),
                },
                Page::Settings => self
                    .settings_page(text_w(main_w, SETTINGS_MAX_W), cx)
                    .into_any_element(),
                Page::Online | Page::OnlineFavourites | Page::OnlineRecent => match &self.online {
                    Some(view) => div().size_full().child(view.clone()).into_any_element(),
                    None => div()
                        .p_4()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Set your Assetto Corsa folder in Settings to play online.")
                        .into_any_element(),
                },
                Page::Replays | Page::PersonalBests | Page::Results => match &self.replays_view {
                    Some(view) => div().size_full().child(view.clone()).into_any_element(),
                    None => div()
                        .p_4()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Set your Assetto Corsa folder in Settings to manage replays.")
                        .into_any_element(),
                },
            }
        };
        let show_status = self.status.as_ref().is_some_and(|(s, err)| {
            *err
                || !s.starts_with("Loaded ")
                || matches!(self.page, Page::QuickDrive | Page::Cars | Page::Tracks)
        });
        let status: SharedString = if show_status {
            self.status.as_ref().map(|(s, _)| s.clone()).unwrap_or_default().into()
        } else {
            SharedString::default()
        };
        let status_err = self.status.as_ref().is_some_and(|(_, e)| *e);

        div()
            .id("cm-root")
            .role(gpui::Role::Application)
            .aria_label("Content Manager (Rust)")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .relative()
            .track_focus(&self.root_focus)
            .can_drop(|value, _, _| value.is::<ExternalPaths>())
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.border_2().border_color(theme::accent())
            })
            .on_drop(cx.listener(Self::on_drop_files))
            .on_key_down(cx.listener(Self::root_key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.time_dragging {
                    if e.pressed_button == Some(MouseButton::Left) {
                        this.set_time_from_x(e.position.x, cx);
                    } else {
                        // Button released outside the window: the up event never reached us.
                        this.time_dragging = false;
                    }
                }
                if this.input_device != InputDevice::Mouse {
                    this.input_device = InputDevice::Mouse;
                    if let Some(events) = &this.events {
                        events.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(mods_view) = &this.mods_view {
                        mods_view.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(apps_view) = &this.apps_view {
                        apps_view.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(csp_view) = &this.csp_view {
                        csp_view.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(online) = &this.online {
                        online.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(replays) = &this.replays_view {
                        replays.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    if let Some(setups) = &this.setups_view {
                        setups.update(cx, |v, cx| v.set_input_device(InputDevice::Mouse, cx));
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.time_dragging = false),
            )
            .child(self.tab_bar(cx))
            .child(div().flex_1().min_h_0().min_w_0().child(page))
            .child(self.footer_bar(status, status_err, cx))
            .children(if self.page == Page::QuickDrive && self.picker.is_none() && !self.grid_editor_open {
                self.weather_menu_overlay(window, cx)
            } else {
                None
            })
            .children(if self.page == Page::QuickDrive && self.picker.is_none() && !self.grid_editor_open {
                self.wfx_ctrl_menu_overlay(window, cx)
            } else {
                None
            })
            .children(self.grid_editor_overlay(cx))
            .children(self.picker.map(|_| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .bg(theme::bg())
                    .child(self.picker_sheet(cx))
            }))
            .children(self.support_modal_overlay(cx))
            .when(cx.has_active_drag(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(theme::TOP_BAR_H + 12.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded(px(theme::RADIUS_MD))
                                .bg(theme::surface())
                                .border_1()
                                .border_color(theme::accent())
                                .shadow(vec![BoxShadow {
                                    color: theme::shadow().into(),
                                    offset: point(px(0.), px(6.)),
                                    blur_radius: px(20.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text())
                                .child(icons::icon(icons::UPLOAD, 16.).text_color(theme::accent()))
                                .child("Drop archive or PP filter .ini to install"),
                        ),
                )
            })
    }
}
