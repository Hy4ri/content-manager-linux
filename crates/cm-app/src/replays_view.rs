//! Replays manager, Personal Bests leaderboard, and post-race results history view.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{
    content::{self, Car, TrackEntry},
    launch,
    replays::{self, ReplayEntry},
    results::{
        self, MergedPersonalBest, MergedPersonalBests, PbOrigin, ResultsStore, SetupMatchKind,
    },
    settings::ProtonInputSettings,
    setups::{self, SetupEntry},
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, prelude::FluentBuilder, px,
};

use crate::app::Content;
use crate::events_view::Running;
use crate::icons;
use crate::nav::{InputDevice, NavAction, PadKind};
use crate::text_input::TextInput;
use crate::theme;
use crate::widgets::{
    BadgeTone, SwitchSubTab, badge, button, button_icon, chip, danger_button, filter_pill,
    focus_ring_card_bordered, group_card, group_header, h_scroller, panel, picture,
    primary_button_icon, segmented, shorten_path, stat_tile, sub_tabs, track_map,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Saved,
    PersonalBests,
    History,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PbSort {
    ByTrack,
    Fastest,
    Recent,
}

impl PbSort {
    fn next(self) -> Self {
        match self {
            Self::ByTrack => Self::Fastest,
            Self::Fastest => Self::Recent,
            Self::Recent => Self::ByTrack,
        }
    }
}

/// Emitted when the user clicks a setup link on a Personal Best row.
#[derive(Clone, Debug)]
pub struct OpenSetupLink {
    pub car_id: String,
    pub track_id: String,
    pub setup_path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct ReplayLaunchConfig {
    pub proton: Option<PathBuf>,
    pub input: ProtonInputSettings,
}

pub struct ReplaysView {
    pub root: PathBuf,
    source: Source,
    config: ReplayLaunchConfig,
    content: Arc<Content>,
    replays: Vec<ReplayEntry>,
    results: ResultsStore,
    merged_pbs: MergedPersonalBests,
    setups: Vec<SetupEntry>,
    pb_search: Entity<TextInput>,
    pb_track_filter: Option<String>,
    pb_car_filter: Option<String>,
    pb_sort: PbSort,
    pb_selected: usize,
    track_chips_scroll: ScrollHandle,
    car_chips_scroll: ScrollHandle,
    selected: usize,
    confirm_delete: Option<PathBuf>,
    running: bool,
    status: Option<(String, bool)>,
    input_device: InputDevice,
    connected_pad: Option<PadKind>,
    scroll: ScrollHandle,
}

impl EventEmitter<Running> for ReplaysView {}
impl EventEmitter<SwitchSubTab> for ReplaysView {}
impl EventEmitter<OpenSetupLink> for ReplaysView {}

fn is_boundary_char(c: char) -> bool {
    matches!(c, '_' | '-' | '.' | ' ' | '/' | '\\')
}

/// Checks if `needle` appears in `haystack` at token boundaries (both lowercased).
fn contains_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_ok = haystack[..pos].chars().next_back().is_none_or(is_boundary_char);
        let after_ok = haystack[end..].chars().next().is_none_or(is_boundary_char);
        if before_ok && after_ok {
            return true;
        }
        start = pos + needle.len().max(1);
    }
    false
}

fn format_source_label(source: &str) -> &str {
    match source {
        "quick_drive" => "Quick Drive",
        "online" => "Online",
        "career" => "Career",
        "event" => "Event",
        "personalbest_ini" => "AC PB",
        "" => "Session",
        other => other,
    }
}

fn format_pb_origin(pb: &MergedPersonalBest) -> &str {
    match pb.origin {
        PbOrigin::PersonalBestIni => "AC PB",
        PbOrigin::Both => "AC + CM",
        PbOrigin::ResultsHistory => format_source_label(&pb.source),
    }
}

fn rank_color(rank: usize) -> gpui::Rgba {
    match rank {
        1 => theme::medal_gold(),
        2 => theme::medal_silver(),
        3 => theme::medal_bronze(),
        _ => theme::muted(),
    }
}

fn search_box(input: Entity<TextInput>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .min_h(px(theme::MIN_TARGET_H))
        .px_2p5()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::border_strong())
        .child(icons::icon(icons::SEARCH, 14.).text_color(theme::muted()))
        .child(div().flex().flex_1().min_w_0().child(input))
}

/// Track thumbnail: real `preview.png` photo when available, falling back to racing line / outline.
fn track_thumb(track: Option<&TrackEntry>, w: f32, h: f32) -> impl IntoElement {
    let inner = match track {
        Some(t) if t.layout.preview.is_some() => {
            picture(t.layout.preview.clone(), h).w(px(w)).into_any_element()
        }
        Some(t) if t.layout.racing_line.is_some() || t.layout.outline.is_some() => track_map(
            t.layout.racing_line.clone(),
            t.layout.outline.clone(),
            h - 4.0,
        )
        .into_any_element(),
        _ => div()
            .text_xs()
            .text_color(theme::faint())
            .child("Track")
            .into_any_element(),
    };
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg())
        .border_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(inner)
}

/// Car thumbnail: real skin `preview.jpg` render when available, falling back to brand badge.
fn car_thumb(car: Option<&Car>, w: f32, h: f32) -> impl IntoElement {
    let preview = car.and_then(|c| c.preview().map(PathBuf::from));
    let badge = car.and_then(|c| c.badge.clone());
    let inner = if preview.is_some() {
        picture(preview, h).w(px(w)).into_any_element()
    } else if let Some(b) = badge {
        img(b)
            .size(px((h - 8.0).max(16.0)))
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        div()
            .text_xs()
            .text_color(theme::faint())
            .child("Car")
            .into_any_element()
    };
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg())
        .border_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(inner)
}

fn car_badge_opt(car: Option<&Car>, size: f32) -> Option<gpui::AnyElement> {
    let badge = car?.badge.clone()?;
    Some(
        img(badge)
            .size(px(size))
            .flex_shrink_0()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
    )
}

impl ReplaysView {
    pub fn new(
        root: PathBuf,
        source: Source,
        config: ReplayLaunchConfig,
        content: Arc<Content>,
        cx: &mut Context<Self>,
    ) -> Self {
        let replays = replays::list_replays(&root);
        let results = ResultsStore::load().unwrap_or_default();
        let merged_pbs = results::load_merged_personal_bests(&results, Some(&root));
        let setups = setups::list_all(&root);
        let pb_search = cx.new(|cx| TextInput::new(cx, "Filter by track or car…", ""));
        cx.observe(&pb_search, |this, _, cx| {
            this.pb_selected = 0;
            cx.notify();
        })
        .detach();
        Self {
            root,
            source,
            config,
            content,
            replays,
            results,
            merged_pbs,
            setups,
            pb_search,
            pb_track_filter: None,
            pb_car_filter: None,
            pb_sort: PbSort::ByTrack,
            pb_selected: 0,
            track_chips_scroll: ScrollHandle::new(),
            car_chips_scroll: ScrollHandle::new(),
            selected: 0,
            confirm_delete: None,
            running: false,
            status: None,
            input_device: InputDevice::default(),
            connected_pad: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.source == Source::PersonalBests && self.pb_search.read(cx).is_focused(window)
    }

    pub fn configure(&mut self, config: ReplayLaunchConfig) {
        self.config = config;
    }

    pub fn set_content(&mut self, content: Arc<Content>, cx: &mut Context<Self>) {
        self.content = content;
        cx.notify();
    }

    pub fn set_source(&mut self, source: Source, cx: &mut Context<Self>) {
        if self.source != source {
            self.source = source;
            self.confirm_delete = None;
            self.refresh(cx);
        }
    }

    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.running != running {
            self.running = running;
            cx.notify();
        }
    }

    pub fn set_input_device(&mut self, device: InputDevice, cx: &mut Context<Self>) {
        if self.input_device != device {
            self.input_device = device;
            cx.notify();
        }
    }

    pub fn set_connected_pad(&mut self, pad: Option<PadKind>, cx: &mut Context<Self>) {
        if self.connected_pad != pad {
            self.connected_pad = pad;
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.replays = replays::list_replays(&self.root);
        self.results = ResultsStore::load().unwrap_or_default();
        self.merged_pbs = results::load_merged_personal_bests(&self.results, Some(&self.root));
        self.setups = setups::list_all(&self.root);
        if let Some(tf) = &self.pb_track_filter
            && !self
                .merged_pbs
                .entries
                .iter()
                .any(|e| results::normalize_track_key(&e.track) == *tf)
        {
            self.pb_track_filter = None;
        }
        if let Some(cf) = &self.pb_car_filter
            && !self
                .merged_pbs
                .entries
                .iter()
                .any(|e| results::normalize_car_key(&e.car) == *cf)
        {
            self.pb_car_filter = None;
        }
        if self.replays.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.replays.len() {
            self.selected = self.replays.len() - 1;
        }
        let pb_len = self.visible_pbs(cx).len();
        if pb_len == 0 {
            self.pb_selected = 0;
        } else if self.pb_selected >= pb_len {
            self.pb_selected = pb_len - 1;
        }
        if let Some(p) = &self.confirm_delete
            && !self.replays.iter().any(|r| &r.path == p)
        {
            self.confirm_delete = None;
        }
        cx.notify();
    }

    fn resolve_car(&self, raw: &str) -> Option<&Car> {
        let key = raw.trim();
        if key.is_empty() {
            return None;
        }
        self.content
            .cars
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(key))
    }

    fn resolve_track(&self, raw: &str) -> Option<&TrackEntry> {
        let key = raw.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        let mut fallback: Option<&TrackEntry> = None;
        for t in &self.content.tracks {
            let tid = t.track_id.to_ascii_lowercase();
            if let Some(lid) = &t.layout.layout_id {
                let lid_low = lid.to_ascii_lowercase();
                if key == format!("{tid}-{lid_low}")
                    || key == format!("{tid}/{lid_low}")
                    || key == format!("{tid}_{lid_low}")
                {
                    return Some(t);
                }
            } else if key == tid {
                return Some(t);
            }
            if fallback.is_none() && key == tid {
                fallback = Some(t);
            }
        }
        fallback
    }

    fn identify_replay(&self, entry: &ReplayEntry) -> (Option<&Car>, Option<&TrackEntry>) {
        let hay = entry.file_name.to_ascii_lowercase();
        let best_car = self
            .content
            .cars
            .iter()
            .filter(|c| contains_token(&hay, &c.id.to_ascii_lowercase()))
            .max_by_key(|c| c.id.len());

        let mut best_track: Option<(&TrackEntry, usize)> = None;
        for t in &self.content.tracks {
            let tid = t.track_id.to_ascii_lowercase();
            if let Some(lid) = &t.layout.layout_id {
                let lid_low = lid.to_ascii_lowercase();
                for pat in [format!("{tid}-{lid_low}"), format!("{tid}_{lid_low}")] {
                    if contains_token(&hay, &pat)
                        && best_track.is_none_or(|(_, len)| pat.len() > len)
                    {
                        best_track = Some((t, pat.len()));
                    }
                }
            }
            if contains_token(&hay, &tid) && best_track.is_none_or(|(_, len)| tid.len() > len) {
                best_track = Some((t, tid.len()));
            }
        }
        (best_car, best_track.map(|(t, _)| t))
    }

    fn track_display_name(&self, raw: &str) -> String {
        self.resolve_track(raw)
            .map(|t| t.layout.name.clone())
            .unwrap_or_else(|| raw.to_owned())
    }

    fn car_display_name(&self, raw: &str) -> String {
        self.resolve_car(raw)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| raw.to_owned())
    }

    fn has_pb_filters(&self, cx: &App) -> bool {
        self.pb_track_filter.is_some()
            || self.pb_car_filter.is_some()
            || !self.pb_search.read(cx).text().trim().is_empty()
    }

    fn clear_pb_filters(&mut self, cx: &mut Context<Self>) {
        self.pb_track_filter = None;
        self.pb_car_filter = None;
        self.pb_search.update(cx, |i, cx| i.set_text("", cx));
        self.pb_selected = 0;
        cx.notify();
    }

    /// Indices into `self.merged_pbs.entries` matching active filters, sorted according to `pb_sort`.
    fn visible_pbs(&self, cx: &App) -> Vec<usize> {
        let query = self.pb_search.read(cx).text().trim().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();

        let mut indices: Vec<usize> = self
            .merged_pbs
            .entries
            .iter()
            .enumerate()
            .filter(|(_, pb)| {
                if let Some(tf) = &self.pb_track_filter
                    && results::normalize_track_key(&pb.track) != *tf
                {
                    return false;
                }
                if let Some(cf) = &self.pb_car_filter
                    && results::normalize_car_key(&pb.car) != *cf
                {
                    return false;
                }
                if terms.is_empty() {
                    return true;
                }
                let track_name = self.track_display_name(&pb.track).to_lowercase();
                let car_name = self.car_display_name(&pb.car).to_lowercase();
                let hay = format!(
                    "{} {} {} {}",
                    track_name,
                    pb.track.to_lowercase(),
                    car_name,
                    pb.car.to_lowercase()
                );
                terms.iter().all(|w| hay.contains(w))
            })
            .map(|(i, _)| i)
            .collect();

        match self.pb_sort {
            PbSort::ByTrack => {
                indices.sort_by(|&a, &b| {
                    let pa = &self.merged_pbs.entries[a];
                    let pb = &self.merged_pbs.entries[b];
                    let ta = self.track_display_name(&pa.track);
                    let tb = self.track_display_name(&pb.track);
                    content::natural_cmp(&ta, &tb)
                        .then_with(|| {
                            results::normalize_track_key(&pa.track)
                                .cmp(&results::normalize_track_key(&pb.track))
                        })
                        .then_with(|| pa.best_lap_ms.cmp(&pb.best_lap_ms))
                        .then_with(|| {
                            content::natural_cmp(
                                &self.car_display_name(&pa.car),
                                &self.car_display_name(&pb.car),
                            )
                        })
                });
            }
            PbSort::Fastest => {
                indices.sort_by(|&a, &b| {
                    let pa = &self.merged_pbs.entries[a];
                    let pb = &self.merged_pbs.entries[b];
                    pa.best_lap_ms
                        .cmp(&pb.best_lap_ms)
                        .then_with(|| {
                            content::natural_cmp(
                                &self.track_display_name(&pa.track),
                                &self.track_display_name(&pb.track),
                            )
                        })
                        .then_with(|| {
                            content::natural_cmp(
                                &self.car_display_name(&pa.car),
                                &self.car_display_name(&pb.car),
                            )
                        })
                });
            }
            PbSort::Recent => {
                indices.sort_by(|&a, &b| {
                    let pa = &self.merged_pbs.entries[a];
                    let pb = &self.merged_pbs.entries[b];
                    pb.timestamp
                        .cmp(&pa.timestamp)
                        .then_with(|| pa.best_lap_ms.cmp(&pb.best_lap_ms))
                });
            }
        }

        indices
    }

    fn setup_link_for(&self, pb: &MergedPersonalBest) -> (usize, usize, Option<OpenSetupLink>) {
        let resolved_track = self.resolve_track(&pb.track);
        let base_track = resolved_track.map(|t| t.track_id.as_str());
        let matches = results::linked_setups(&self.setups, &pb.car, &pb.track, base_track);
        if matches.is_empty() {
            return (0, 0, None);
        }
        let track_specific = matches
            .iter()
            .filter(|(_, k)| *k == SetupMatchKind::TrackSpecific)
            .count();
        let generic = matches.len() - track_specific;
        let first = matches[0].0;
        let target_track = base_track
            .map(str::to_owned)
            .or_else(|| {
                (matches[0].1 == SetupMatchKind::TrackSpecific).then(|| first.track_id.clone())
            })
            .unwrap_or_else(|| pb.track.clone());
        let link = OpenSetupLink {
            car_id: first.car_id.clone(),
            track_id: target_track,
            setup_path: Some(first.path.clone()),
        };
        (track_specific, generic, Some(link))
    }

    fn open_selected_pb_setup(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_pbs(cx);
        let Some(&idx) = visible.get(self.pb_selected) else {
            return;
        };
        let pb = self.merged_pbs.entries[idx].clone();
        let (_, _, link) = self.setup_link_for(&pb);
        if let Some(link) = link {
            self.status = None;
            cx.emit(link);
        } else {
            self.status = Some((
                format!(
                    "No saved setup found for {} on {}.",
                    self.car_display_name(&pb.car),
                    self.track_display_name(&pb.track)
                ),
                true,
            ));
            cx.notify();
        }
    }

    pub fn hints(&self) -> Vec<(NavAction, &'static str)> {
        match self.source {
            Source::Saved => {
                let mut h = vec![
                    (NavAction::SubPrev, "Prev page"),
                    (NavAction::SubNext, "Next page"),
                    (NavAction::Up, "Move"),
                    (NavAction::Confirm, "Launch"),
                ];
                if self.confirm_delete.is_some() {
                    h.push((NavAction::Secondary, "Confirm delete"));
                    h.push((NavAction::Back, "Cancel"));
                } else {
                    h.push((NavAction::Secondary, "Delete"));
                    h.push((NavAction::Search, "Refresh"));
                    h.push((NavAction::Back, "Back"));
                }
                h
            }
            Source::PersonalBests => vec![
                (NavAction::SubPrev, "Prev page"),
                (NavAction::SubNext, "Next page"),
                (NavAction::Up, "Move"),
                (NavAction::Confirm, "Open setup"),
                (NavAction::Secondary, "Sort"),
                (NavAction::Search, "Refresh"),
                (NavAction::Back, "Back"),
            ],
            Source::History => vec![
                (NavAction::SubPrev, "Prev page"),
                (NavAction::SubNext, "Next page"),
                (NavAction::Search, "Refresh"),
                (NavAction::Back, "Back"),
            ],
        }
    }

    pub fn pad(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        if self.source == Source::PersonalBests {
            let count = self.visible_pbs(cx).len();
            return match name {
                "DPAD_UP" | "UP" => {
                    if count > 0 {
                        self.pb_selected = self.pb_selected.saturating_sub(1);
                        cx.notify();
                    }
                    true
                }
                "DPAD_DOWN" | "DOWN" => {
                    if count > 0 {
                        self.pb_selected = (self.pb_selected + 1).min(count - 1);
                        cx.notify();
                    }
                    true
                }
                "A" => {
                    self.open_selected_pb_setup(cx);
                    true
                }
                "X" => {
                    self.pb_sort = self.pb_sort.next();
                    self.pb_selected = 0;
                    cx.notify();
                    true
                }
                "Y" => {
                    self.refresh(cx);
                    true
                }
                "B" if self.has_pb_filters(cx) => {
                    self.clear_pb_filters(cx);
                    true
                }
                "B" => false,
                _ => false,
            };
        }
        if self.source == Source::History {
            if name == "Y" {
                self.refresh(cx);
                return true;
            }
            return false;
        }
        match name {
            "DPAD_UP" | "UP" => {
                if !self.replays.is_empty() {
                    self.selected = self.selected.saturating_sub(1);
                    self.confirm_delete = None;
                    cx.notify();
                }
                true
            }
            "DPAD_DOWN" | "DOWN" => {
                if !self.replays.is_empty() {
                    self.selected = (self.selected + 1).min(self.replays.len() - 1);
                    self.confirm_delete = None;
                    cx.notify();
                }
                true
            }
            "A" => {
                self.launch_selected(cx);
                true
            }
            "X" => {
                self.request_or_confirm_delete(self.selected, cx);
                true
            }
            "Y" => {
                self.refresh(cx);
                true
            }
            "B" if self.confirm_delete.take().is_some() => {
                self.status = None;
                cx.notify();
                true
            }
            "B" => false,
            _ => false,
        }
    }

    fn launch_selected(&mut self, cx: &mut Context<Self>) {
        if self.running {
            self.status = Some(("Assetto Corsa is already running.".into(), true));
            cx.notify();
            return;
        }
        let Some(replay) = self.replays.get(self.selected).cloned() else {
            return;
        };
        let root = self.root.clone();
        let ini_name = replay.ini_filename();
        if let Err(e) = launch::write_replay_race_ini(&root, &ini_name) {
            self.status = Some((format!("Couldn't prepare replay: {e:#}"), true));
            cx.notify();
            return;
        }
        let opts = launch::LaunchOptions {
            proton: self.config.proton.clone(),
            input: self.config.input.clone(),
        };
        match launch::start(&root, &opts) {
            Ok(mut child) => {
                self.running = true;
                self.confirm_delete = None;
                self.status = Some((format!("Playing {}…", replay.file_name), false));
                cx.emit(Running(true));
                cx.notify();
                let name = replay.file_name.clone();
                cx.spawn(async move |this, cx| {
                    let exit = cx
                        .background_executor()
                        .spawn(async move { child.wait() })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.running = false;
                        cx.emit(Running(false));
                        this.status = Some(match exit {
                            Ok(c) if c.success() => (format!("Finished replay {name}."), false),
                            Ok(c) => (format!("Game exited with {c}."), true),
                            Err(e) => (format!("Lost track of the game: {e}"), true),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(e) => {
                self.status = Some((format!("Couldn't start Assetto Corsa: {e:#}"), true));
                cx.notify();
            }
        }
    }

    fn request_or_confirm_delete(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(replay) = self.replays.get(index).cloned() else {
            return;
        };
        self.selected = index;
        if self.confirm_delete.as_ref() == Some(&replay.path) {
            match replays::delete_replay(&self.root, &replay.path) {
                Ok(()) => {
                    self.confirm_delete = None;
                    self.status = Some((format!("Deleted {}.", replay.file_name), false));
                    self.refresh(cx);
                }
                Err(e) => {
                    self.confirm_delete = None;
                    self.status = Some((format!("Delete failed: {e:#}"), true));
                    cx.notify();
                }
            }
        } else {
            self.confirm_delete = Some(replay.path);
            self.status = Some((
                format!("Click Confirm delete to remove {}.", replay.file_name),
                true,
            ));
            cx.notify();
        }
    }

    fn pad_label(&self, a: NavAction) -> Option<&'static str> {
        self.connected_pad.map(|p| p.input_device().label(a))
    }

    fn replays_sub_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let active = match self.source {
            Source::Saved => 0,
            Source::PersonalBests => 1,
            Source::History => 2,
        };
        let items = ["Replays", "Personal Bests", "History"]
            .into_iter()
            .enumerate()
            .map(|(i, lbl)| {
                chip(("replays-subtab", i), lbl, i == active)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SwitchSubTab(i))))
            })
            .collect();
        sub_tabs(
            items,
            self.pad_label(NavAction::SubPrev),
            self.pad_label(NavAction::SubNext),
        )
    }

    fn render_saved(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let shows_focus = self.input_device.shows_focus();
        let total_bytes: u64 = self.replays.iter().map(|r| r.size_bytes).sum();
        let replay_dir = replays::replays_dir(&self.root);

        let count_label = if self.replays.len() == 1 {
            format!("1 replay · {}", replays::format_size(total_bytes))
        } else {
            format!(
                "{} replays · {}",
                self.replays.len(),
                replays::format_size(total_bytes)
            )
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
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
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Replays"))
                            .child(self.replays_sub_tabs(cx)),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(count_label)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        button_icon("replays-refresh", icons::REFRESH, "Refresh").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                            }),
                        ),
                    ),
            );

        let body = if self.replays.is_empty() {
            let folder_hint = match replay_dir {
                Some(d) => format!("No replay files found in {}.", shorten_path(&d)),
                None => "AC Documents folder not found yet. Launch Assetto Corsa from Steam once so Proton creates its prefix.".into(),
            };
            panel()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().text_color(theme::text()).child("No saved replays yet"))
                .child(div().text_xs().text_color(theme::muted()).child(folder_hint))
                .into_any_element()
        } else {
            let mut list = div().flex().flex_col().gap_2();
            for (idx, item) in self.replays.iter().enumerate() {
                let is_selected = idx == self.selected;
                let is_confirming = self.confirm_delete.as_ref() == Some(&item.path);
                let is_temp = !item.category.is_empty();
                let (car, track) = self.identify_replay(item);

                let title = track
                    .map(|t| t.layout.name.clone())
                    .unwrap_or_else(|| item.file_name.clone());
                let car_label = car.map(|c| c.name.clone());
                let meta_parts = format!(
                    "{} · {}",
                    replays::format_size(item.size_bytes),
                    results::format_timestamp(item.modified)
                );

                let delete_label = if is_confirming {
                    "Confirm delete"
                } else {
                    "Delete"
                };

                let rest_border = if is_confirming {
                    theme::error_border()
                } else if is_selected {
                    theme::active_pill_border()
                } else {
                    theme::border()
                };

                let row = focus_ring_card_bordered(
                    div()
                        .id(("replay-row", idx))
                        .w_full()
                        .p_3()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(if is_selected {
                            theme::active_pill()
                        } else {
                            theme::surface()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.selected != idx {
                                this.selected = idx;
                                this.confirm_delete = None;
                                cx.notify();
                            }
                        })),
                    shows_focus && is_selected,
                    rest_border,
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(track_thumb(track, 96.0, 54.0))
                        .child(car_thumb(car, 96.0, 54.0)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .truncate()
                                        .child(title),
                                )
                                .when_some(item.session_kind.clone(), |d, kind| {
                                    d.child(badge(kind, BadgeTone::Neutral))
                                })
                                .when(is_temp, |d| {
                                    d.child(badge("Temp", BadgeTone::Warn))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .text_color(theme::muted())
                                .min_w_0()
                                .when_some(car_badge_opt(car, 16.0), |d, b| d.child(b))
                                .when_some(car_label, |d, name| {
                                    d.child(div().truncate().child(name))
                                        .child(div().text_color(theme::faint()).child("·"))
                                })
                                .child(div().flex_shrink_0().child(meta_parts)),
                        )
                        .when(track.is_some(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .truncate()
                                    .child(item.file_name.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(if is_selected {
                            primary_button_icon(("replay-launch", idx), icons::PLAY, "Launch", None)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected = idx;
                                    this.launch_selected(cx);
                                }))
                        } else {
                            button_icon(("replay-launch", idx), icons::PLAY, "Launch")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected = idx;
                                    this.launch_selected(cx);
                                }))
                        })
                        .child(
                            danger_button(("replay-del", idx), delete_label, is_confirming)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_or_confirm_delete(idx, cx);
                                })),
                        ),
                );
                list = list.child(row);
            }
            list.into_any_element()
        };

        div().flex().flex_col().gap_3().child(header).child(body)
    }

    fn render_setup_link_cell(
        &self,
        row_id: usize,
        pb: &MergedPersonalBest,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (track_spec, generic, link) = self.setup_link_for(pb);
        let cell = div()
            .w(px(116.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end();
        let Some(link) = link else {
            return cell.child(div().text_xs().text_color(theme::faint()).child("No setup"));
        };
        let label = if track_spec > 0 {
            let total = track_spec + generic;
            if total == 1 {
                "1 setup".to_string()
            } else {
                format!("{total} setups")
            }
        } else if generic == 1 {
            "1 generic".to_string()
        } else {
            format!("{generic} generic")
        };
        let is_specific = track_spec > 0;
        let btn = div()
            .id(("pb-setup-link", row_id))
            .role(gpui::Role::Button)
            .aria_label(format!("Open {label}"))
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(if is_specific {
                theme::border_strong()
            } else {
                theme::border()
            })
            .bg(if is_specific {
                theme::raised()
            } else {
                theme::input_bg()
            })
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(if is_specific {
                theme::text()
            } else {
                theme::muted()
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::overlay()).text_color(theme::text()))
            .child(icons::icon(icons::SLIDERS, 12.).text_color(if is_specific {
                theme::text()
            } else {
                theme::muted()
            }))
            .child(label)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(link.clone());
            }));
        cell.child(btn)
    }

    fn render_pb_grouped_row(
        &self,
        flat_pos: usize,
        rank: usize,
        pb: &MergedPersonalBest,
        is_selected: bool,
        shows_focus: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let car = self.resolve_car(&pb.car);
        let car_name = self.car_display_name(&pb.car);
        let delta_ms = self
            .merged_pbs
            .delta_to_track_best(&pb.track, pb.best_lap_ms)
            .unwrap_or(0);
        let delta_el = if delta_ms == 0 {
            badge("BEST", BadgeTone::Ok).into_any_element()
        } else {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(results::format_delta_ms(delta_ms))
                .into_any_element()
        };
        let sub_meta = if pb.sessions_count > 0 {
            format!(
                "{} · {} session{}",
                pb.car,
                pb.sessions_count,
                if pb.sessions_count == 1 { "" } else { "s" }
            )
        } else {
            pb.car.clone()
        };
        let rest_border = if is_selected {
            theme::active_pill_border()
        } else {
            theme::divider()
        };

        focus_ring_card_bordered(
            div()
                .id(("pb-row", flat_pos))
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_selected {
                    theme::active_pill()
                } else {
                    theme::surface()
                })
                .hover(|s| {
                    if is_selected {
                        s
                    } else {
                        s.bg(theme::raised())
                    }
                })
                .flex()
                .items_center()
                .gap_3()
                .text_xs()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.pb_selected != flat_pos {
                        this.pb_selected = flat_pos;
                        cx.notify();
                    }
                })),
            shows_focus && is_selected,
            rest_border,
        )
        .child(
            div()
                .w(px(36.0))
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(rank_color(rank))
                .child(format!("#{rank}")),
        )
        .child(car_thumb(car, 64.0, 36.0))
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
                        .min_w_0()
                        .when_some(car_badge_opt(car, 16.0), |d, b| d.child(b))
                        .child(
                            div()
                                .w(px(340.0))
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .truncate()
                                .child(car_name),
                        ),
                )
                .child(
                    div()
                        .w(px(360.0))
                        .text_xs()
                        .text_color(theme::faint())
                        .truncate()
                        .child(sub_meta),
                ),
        )
        .child(
            div()
                .w(px(94.0))
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if delta_ms == 0 {
                    theme::ok()
                } else {
                    theme::text()
                })
                .child(results::format_lap_ms(pb.best_lap_ms)),
        )
        .child(
            div()
                .w(px(102.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(delta_el),
        )
        .child(
            div()
                .w(px(90.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(badge(format_pb_origin(pb), BadgeTone::Neutral)),
        )
        .child(
            div()
                .w(px(114.0))
                .flex_shrink_0()
                .text_color(theme::faint())
                .child(results::format_timestamp(pb.timestamp)),
        )
        .child(self.render_setup_link_cell(flat_pos, pb, cx))
    }

    fn render_pb_flat_row(
        &self,
        flat_pos: usize,
        rank: usize,
        pb: &MergedPersonalBest,
        is_selected: bool,
        shows_focus: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let track = self.resolve_track(&pb.track);
        let car = self.resolve_car(&pb.car);
        let track_name = self.track_display_name(&pb.track);
        let car_name = self.car_display_name(&pb.car);
        let delta_ms = self
            .merged_pbs
            .delta_to_track_best(&pb.track, pb.best_lap_ms)
            .unwrap_or(0);
        let delta_el = if delta_ms == 0 {
            badge("BEST", BadgeTone::Ok).into_any_element()
        } else {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(results::format_delta_ms(delta_ms))
                .into_any_element()
        };
        let rest_border = if is_selected {
            theme::active_pill_border()
        } else {
            theme::divider()
        };

        focus_ring_card_bordered(
            div()
                .id(("pb-row", flat_pos))
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_selected {
                    theme::active_pill()
                } else {
                    theme::surface()
                })
                .hover(|s| {
                    if is_selected {
                        s
                    } else {
                        s.bg(theme::raised())
                    }
                })
                .flex()
                .items_center()
                .gap_3()
                .text_xs()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.pb_selected != flat_pos {
                        this.pb_selected = flat_pos;
                        cx.notify();
                    }
                })),
            shows_focus && is_selected,
            rest_border,
        )
        .child(
            div()
                .w(px(34.0))
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(rank_color(rank))
                .child(format!("#{rank}")),
        )
        .child(
            div()
                .w(px(114.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(track_thumb(track, 54.0, 32.0))
                .child(car_thumb(car, 54.0, 32.0)),
        )
        .child(
            div()
                .w(px(185.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w(px(185.0))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .truncate()
                        .child(track_name),
                )
                .child(
                    div()
                        .w(px(185.0))
                        .text_xs()
                        .text_color(theme::faint())
                        .truncate()
                        .child(results::format_timestamp(pb.timestamp)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .when_some(car_badge_opt(car, 16.0), |d, b| d.child(b))
                .child(
                    div()
                        .w(px(240.0))
                        .text_color(theme::muted())
                        .truncate()
                        .child(car_name),
                ),
        )
        .child(
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if delta_ms == 0 {
                    theme::ok()
                } else {
                    theme::text()
                })
                .child(results::format_lap_ms(pb.best_lap_ms)),
        )
        .child(
            div()
                .w(px(96.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(delta_el),
        )
        .child(
            div()
                .w(px(86.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(badge(format_pb_origin(pb), BadgeTone::Neutral)),
        )
        .child(self.render_setup_link_cell(flat_pos, pb, cx))
    }

    fn render_personal_bests(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let shows_focus = self.input_device.shows_focus();
        let total_pbs = self.merged_pbs.entries.len();
        let visible = self.visible_pbs(cx);
        let selected_pos = if visible.is_empty() {
            0
        } else {
            self.pb_selected.min(visible.len() - 1)
        };
        let has_filters = self.has_pb_filters(cx);

        // Distinct tracks and cars across all merged PBs for filter chips.
        let mut track_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        let mut car_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        let mut linked_setup_combos = 0usize;
        for pb in &self.merged_pbs.entries {
            let tk = results::normalize_track_key(&pb.track);
            let tname = self.track_display_name(&pb.track);
            track_counts
                .entry(tk)
                .and_modify(|(_, n)| *n += 1)
                .or_insert((tname, 1));
            let ck = results::normalize_car_key(&pb.car);
            let cname = self.car_display_name(&pb.car);
            car_counts
                .entry(ck)
                .and_modify(|(_, n)| *n += 1)
                .or_insert((cname, 1));
            if self.setup_link_for(pb).2.is_some() {
                linked_setup_combos += 1;
            }
        }
        let mut track_options: Vec<(String, String, usize)> = track_counts
            .into_iter()
            .map(|(k, (name, count))| (k, name, count))
            .collect();
        track_options.sort_by(|a, b| content::natural_cmp(&a.1, &b.1));

        let mut car_options: Vec<(String, String, usize)> = car_counts
            .into_iter()
            .map(|(k, (name, count))| (k, name, count))
            .collect();
        car_options.sort_by(|a, b| content::natural_cmp(&a.1, &b.1));

        let subtitle = format!(
            "{} personal best{} · {} from AC personalbest.ini · {} from CM history",
            total_pbs,
            if total_pbs == 1 { "" } else { "s" },
            self.merged_pbs.ini_count,
            self.merged_pbs.history_count,
        );

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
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
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Replays"))
                            .child(self.replays_sub_tabs(cx)),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(subtitle)),
            )
            .child(
                button_icon("pb-refresh", icons::REFRESH, "Refresh").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.refresh(cx);
                    },
                )),
            );

        let ini_warning = self.merged_pbs.ini_error.as_ref().map(|err| {
            panel()
                .px_3()
                .py_2()
                .border_color(theme::error_border())
                .bg(theme::error_soft())
                .text_xs()
                .text_color(theme::error())
                .child(format!("Couldn't read AC personalbest.ini: {err}"))
        });

        let stats_strip = (total_pbs > 0).then(|| {
            div()
                .flex()
                .gap_3()
                .child(stat_tile("Personal bests", total_pbs.to_string()))
                .child(stat_tile("Tracks", track_options.len().to_string()))
                .child(stat_tile("Cars", car_options.len().to_string()))
                .child(stat_tile("With setups", linked_setup_combos.to_string()))
        });

        let sort_bar = segmented(
            [
                (PbSort::ByTrack, "By track"),
                (PbSort::Fastest, "Fastest"),
                (PbSort::Recent, "Recent"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (mode, lbl))| {
                chip(("pb-sort", i), lbl, self.pb_sort == mode).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.pb_sort != mode {
                            this.pb_sort = mode;
                            this.pb_selected = 0;
                            cx.notify();
                        }
                    },
                ))
            })
            .collect(),
        );

        let filter_panel = (total_pbs > 0).then(|| {
            let mut track_strip = div()
                .id("pb-track-chips-inner")
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    filter_pill(
                        "pb-track-all",
                        format!("All tracks ({total_pbs})"),
                        self.pb_track_filter.is_none(),
                    )
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.pb_track_filter.take().is_some() {
                            this.pb_selected = 0;
                            cx.notify();
                        }
                    })),
                );
            for (i, (key, name, count)) in track_options.iter().enumerate() {
                let active = self.pb_track_filter.as_deref() == Some(key.as_str());
                let key_owned = key.clone();
                track_strip = track_strip.child(
                    filter_pill(("pb-track-chip", i), format!("{name} ({count})"), active)
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.pb_track_filter.as_deref() == Some(key_owned.as_str()) {
                                this.pb_track_filter = None;
                            } else {
                                this.pb_track_filter = Some(key_owned.clone());
                            }
                            this.pb_selected = 0;
                            cx.notify();
                        })),
                );
            }

            let mut car_strip = div()
                .id("pb-car-chips-inner")
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    filter_pill(
                        "pb-car-all",
                        format!("All cars ({total_pbs})"),
                        self.pb_car_filter.is_none(),
                    )
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.pb_car_filter.take().is_some() {
                            this.pb_selected = 0;
                            cx.notify();
                        }
                    })),
                );
            for (i, (key, name, count)) in car_options.iter().enumerate() {
                let active = self.pb_car_filter.as_deref() == Some(key.as_str());
                let key_owned = key.clone();
                car_strip = car_strip.child(
                    filter_pill(("pb-car-chip", i), format!("{name} ({count})"), active)
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.pb_car_filter.as_deref() == Some(key_owned.as_str()) {
                                this.pb_car_filter = None;
                            } else {
                                this.pb_car_filter = Some(key_owned.clone());
                            }
                            this.pb_selected = 0;
                            cx.notify();
                        })),
                );
            }

            panel()
                .p_3()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(div().flex().flex_1().min_w_0().child(search_box(self.pb_search.clone())))
                        .child(sort_bar)
                        .when(has_filters, |d| {
                            d.child(button("pb-clear-filters", "Clear").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.clear_pb_filters(cx);
                                },
                            )))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(46.0))
                                .flex_shrink_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::muted())
                                .child("Track"),
                        )
                        .child(
                            div().flex_1().min_w_0().child(h_scroller(
                                "pb-track-chips",
                                &self.track_chips_scroll,
                                theme::surface(),
                                track_strip,
                            )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(46.0))
                                .flex_shrink_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::muted())
                                .child("Car"),
                        )
                        .child(
                            div().flex_1().min_w_0().child(h_scroller(
                                "pb-car-chips",
                                &self.car_chips_scroll,
                                theme::surface(),
                                car_strip,
                            )),
                        ),
                )
        });

        let body = if total_pbs == 0 {
            let ini_hint = match &self.merged_pbs.ini_path {
                Some(p) => format!(
                    "Checked {} and saved cm-rs results. Complete a valid lap in Assetto Corsa to populate the leaderboard.",
                    shorten_path(p)
                ),
                None => "AC Documents folder not found yet. Complete a session or launch Assetto Corsa once via Steam/Proton.".into(),
            };
            panel()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("No personal bests recorded yet"),
                )
                .child(div().text_xs().text_color(theme::muted()).child(ini_hint))
                .into_any_element()
        } else if visible.is_empty() {
            panel()
                .p_4()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child("No lap times match your filters"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .child("Clear the track, car, or search filter to view all personal bests."),
                        ),
                )
                .child(button("pb-empty-reset", "Clear filters").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.clear_pb_filters(cx);
                    },
                )))
                .into_any_element()
        } else if self.pb_sort == PbSort::ByTrack || self.pb_track_filter.is_some() {
            // Grouped per-track leaderboard cards (also used when a single track is filtered).
            let mut groups: Vec<(String, Vec<(usize, usize)>)> = Vec::new();
            for (flat_pos, &entry_idx) in visible.iter().enumerate() {
                let tk = results::normalize_track_key(&self.merged_pbs.entries[entry_idx].track);
                if let Some((last_tk, list)) = groups.last_mut()
                    && *last_tk == tk
                {
                    list.push((flat_pos, entry_idx));
                } else {
                    groups.push((tk, vec![(flat_pos, entry_idx)]));
                }
            }

            let mut container = div().flex().flex_col().gap_3();
            for (group_idx, (track_key, items)) in groups.into_iter().enumerate() {
                let sample_track = &self.merged_pbs.entries[items[0].1].track;
                let track = self.resolve_track(sample_track);
                let track_name = self.track_display_name(sample_track);
                let record_ms = self.merged_pbs.track_record_ms(&track_key);
                let count = items.len();
                let is_filtered_here = self.pb_track_filter.as_deref() == Some(track_key.as_str());
                let key_for_click = track_key.clone();

                let mut card = group_card();
                card = card.child(
                    div()
                        .id(("pb-track-group-hdr", group_idx))
                        .px_4()
                        .py_2p5()
                        .border_b_1()
                        .border_color(theme::divider())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::raised()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.pb_track_filter.as_deref() == Some(key_for_click.as_str()) {
                                this.pb_track_filter = None;
                            } else {
                                this.pb_track_filter = Some(key_for_click.clone());
                            }
                            this.pb_selected = 0;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .min_w_0()
                                .child(track_thumb(track, 68.0, 38.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text())
                                                .child(track_name),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::muted())
                                                .child(format!(
                                                    "{} · {} car{}",
                                                    sample_track,
                                                    count,
                                                    if count == 1 { "" } else { "s" }
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .flex_shrink_0()
                                .when_some(record_ms, |d, ms| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_end()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::faint())
                                                    .child("TRACK RECORD"),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::ok())
                                                    .child(results::format_lap_ms(ms)),
                                            ),
                                    )
                                })
                                .child(badge(
                                    if is_filtered_here {
                                        "All tracks"
                                    } else {
                                        "Filter track"
                                    },
                                    if is_filtered_here {
                                        BadgeTone::Accent
                                    } else {
                                        BadgeTone::Neutral
                                    },
                                )),
                        ),
                );

                // Column header strip inside card (21px = p_2 + px_3 + 1px row border)
                card = card.child(
                    div()
                        .px(px(21.0))
                        .py_1p5()
                        .border_b_1()
                        .border_color(theme::divider())
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .text_color(theme::faint())
                        .child(div().w(px(36.0)).flex_shrink_0().child("Rank"))
                        .child(div().w(px(64.0)).flex_shrink_0())
                        .child(div().flex_1().child("Car"))
                        .child(div().w(px(94.0)).flex_shrink_0().child("Best lap"))
                        .child(div().w(px(102.0)).flex_shrink_0().child("Delta"))
                        .child(div().w(px(90.0)).flex_shrink_0().child("Source"))
                        .child(div().w(px(114.0)).flex_shrink_0().child("Recorded"))
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .child("Setup"),
                        ),
                );

                let mut rows_col = div().p_2().flex().flex_col().gap_1();
                for (rank_zero, (flat_pos, entry_idx)) in items.into_iter().enumerate() {
                    let pb = self.merged_pbs.entries[entry_idx].clone();
                    rows_col = rows_col.child(self.render_pb_grouped_row(
                        flat_pos,
                        rank_zero + 1,
                        &pb,
                        flat_pos == selected_pos,
                        shows_focus,
                        cx,
                    ));
                }
                card = card.child(rows_col);
                container = container.child(card);
            }
            container.into_any_element()
        } else {
            // Flat leaderboard across tracks (Fastest / Recent).
            let title = match self.pb_sort {
                PbSort::Fastest => "Fastest laps",
                PbSort::Recent => "Most recent personal bests",
                PbSort::ByTrack => "Personal bests",
            };
            let meta = format!(
                "{} shown · delta vs each track's best",
                visible.len()
            );
            let mut card = group_card().child(group_header(title, Some(meta.into())));
            card = card.child(
                div()
                    .px(px(21.0))
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme::divider())
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(div().w(px(34.0)).flex_shrink_0().child("#"))
                    .child(div().w(px(114.0)).flex_shrink_0().child("Preview"))
                    .child(div().w(px(185.0)).flex_shrink_0().child("Track"))
                    .child(div().flex_1().child("Car"))
                    .child(div().w(px(88.0)).flex_shrink_0().child("Best lap"))
                    .child(div().w(px(96.0)).flex_shrink_0().child("Track delta"))
                    .child(div().w(px(86.0)).flex_shrink_0().child("Source"))
                    .child(
                        div()
                            .w(px(116.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child("Setup"),
                    ),
            );
            let mut rows_col = div().p_2().flex().flex_col().gap_1();
            for (flat_pos, &entry_idx) in visible.iter().enumerate() {
                let pb = self.merged_pbs.entries[entry_idx].clone();
                rows_col = rows_col.child(self.render_pb_flat_row(
                    flat_pos,
                    flat_pos + 1,
                    &pb,
                    flat_pos == selected_pos,
                    shows_focus,
                    cx,
                ));
            }
            card.child(rows_col).into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .children(ini_warning)
            .children(stats_strip)
            .children(filter_panel)
            .child(body)
    }

    fn render_history(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess_label = if self.results.history.len() == 1 {
            "1 recorded session".to_string()
        } else {
            format!("{} recorded sessions", self.results.history.len())
        };
        let pb_label = if self.merged_pbs.entries.len() == 1 {
            "1 personal best".to_string()
        } else {
            format!("{} personal bests", self.merged_pbs.entries.len())
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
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
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Replays"))
                            .child(self.replays_sub_tabs(cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(format!("{sess_label} · {pb_label}")),
                    ),
            )
            .child(
                button_icon("history-refresh", icons::REFRESH, "Refresh").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.refresh(cx);
                    },
                )),
            );

        let history_section = if self.results.history.is_empty() {
            panel()
                .p_4()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("No recorded sessions yet"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Complete a session from Drive, Online, Career, or Events and cm-rs will log out/race_out.json here."),
                )
                .into_any_element()
        } else {
            let mut card = group_card().child(group_header(
                "Recent sessions",
                Some(format!("Latest {}", self.results.history.len().min(100)).into()),
            ));
            card = card.child(
                div()
                    .px_4()
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme::divider())
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(div().w(px(116.0)).flex_shrink_0())
                    .child(div().w(px(185.0)).flex_shrink_0().child("Track"))
                    .child(div().flex_1().child("Car"))
                    .child(div().w(px(44.0)).flex_shrink_0().child("Pos"))
                    .child(div().w(px(38.0)).flex_shrink_0().child("Laps"))
                    .child(div().w(px(84.0)).flex_shrink_0().child("Best"))
                    .child(div().w(px(88.0)).flex_shrink_0().child("PB delta"))
                    .child(div().w(px(88.0)).flex_shrink_0().child("Source"))
                    .child(div().w(px(114.0)).flex_shrink_0().child("Date")),
            );
            let mut rows = div().p_2().flex().flex_col().gap_1();
            for entry in self.results.history.iter().take(100) {
                let track = self.resolve_track(&entry.track);
                let car = self.resolve_car(&entry.car);
                let track_name = track
                    .map(|t| t.layout.name.clone())
                    .unwrap_or_else(|| entry.track.clone());
                let car_name = car
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| entry.car.clone());

                let pos = entry
                    .position
                    .map(|p| format!("P{p}"))
                    .unwrap_or_else(|| "-".into());
                let laps = entry
                    .laps
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "-".into());
                let best = entry
                    .best_lap_ms
                    .map(results::format_lap_ms)
                    .unwrap_or_else(|| "-".into());
                let pb_delta_el = match (
                    entry.best_lap_ms,
                    self.merged_pbs.combo_pb_ms(&entry.car, &entry.track),
                ) {
                    (Some(ms), Some(pb_ms)) if ms <= pb_ms => {
                        badge("PB", BadgeTone::Ok).into_any_element()
                    }
                    (Some(ms), Some(pb_ms)) => div()
                        .text_color(theme::muted())
                        .child(results::format_delta_ms(ms - pb_ms))
                        .into_any_element(),
                    _ => div().text_color(theme::faint()).child("-").into_any_element(),
                };
                rows = rows.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .child(
                            div()
                                .w(px(116.0))
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(track_thumb(track, 54.0, 32.0))
                                .child(car_thumb(car, 54.0, 32.0)),
                        )
                        .child(
                            div()
                                .w(px(185.0))
                                .flex_shrink_0()
                                .text_color(theme::text())
                                .truncate()
                                .child(track_name),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when_some(car_badge_opt(car, 14.0), |d, b| d.child(b))
                                .child(
                                    div()
                                        .w(px(180.0))
                                        .text_color(theme::muted())
                                        .truncate()
                                        .child(car_name),
                                ),
                        )
                        .child(div().w(px(44.0)).flex_shrink_0().text_color(theme::text()).child(pos))
                        .child(div().w(px(38.0)).flex_shrink_0().text_color(theme::muted()).child(laps))
                        .child(div().w(px(84.0)).flex_shrink_0().text_color(theme::text()).child(best))
                        .child(
                            div()
                                .w(px(88.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(pb_delta_el),
                        )
                        .child(
                            div()
                                .w(px(88.0))
                                .flex_shrink_0()
                                .flex()
                                .child(badge(format_source_label(&entry.source), BadgeTone::Neutral)),
                        )
                        .child(
                            div()
                                .w(px(114.0))
                                .flex_shrink_0()
                                .text_color(theme::faint())
                                .child(results::format_timestamp(entry.timestamp)),
                        ),
                );
            }
            card.child(rows).into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(history_section)
    }
}

impl Render for ReplaysView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status_bar = self.status.as_ref().map(|(msg, is_err)| {
            panel()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(if *is_err {
                    theme::error()
                } else {
                    theme::ok()
                })
                .child(msg.clone())
        });

        let content = match self.source {
            Source::Saved => self.render_saved(cx).into_any_element(),
            Source::PersonalBests => self.render_personal_bests(cx).into_any_element(),
            Source::History => self.render_history(cx).into_any_element(),
        };

        div()
            .id("replays-view-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_4()
            .py_4()
            .child(
                div()
                    .w_full()
                    .max_w(px(theme::CONTENT_MAX_W))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(status_bar)
                    .child(content),
            )
    }
}
