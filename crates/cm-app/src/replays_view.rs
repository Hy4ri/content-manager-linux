//! Replays manager and post-race results history / personal bests view.

use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{
    content::{Car, TrackEntry},
    launch,
    replays::{self, ReplayEntry},
    results::{self, ResultsStore},
    settings::ProtonInputSettings,
};
use gpui::{
    Context, EventEmitter, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Render, ScrollHandle, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::FluentBuilder, px,
};

use crate::app::Content;
use crate::events_view::Running;
use crate::icons;
use crate::nav::{InputDevice, NavAction, PadKind};
use crate::theme;
use crate::widgets::{
    BadgeTone, SwitchSubTab, badge, button_icon, chip, danger_button, focus_ring_card_bordered,
    panel, picture, primary_button_icon, section_title, shorten_path, sub_tabs, track_map,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Saved,
    History,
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
        other => other,
    }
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
        _cx: &mut Context<Self>,
    ) -> Self {
        let replays = replays::list_replays(&root);
        let results = ResultsStore::load().unwrap_or_default();
        Self {
            root,
            source,
            config,
            content,
            replays,
            results,
            selected: 0,
            confirm_delete: None,
            running: false,
            status: None,
            input_device: InputDevice::default(),
            connected_pad: None,
            scroll: ScrollHandle::new(),
        }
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
        if self.replays.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.replays.len() {
            self.selected = self.replays.len() - 1;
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
            Source::History => vec![
                (NavAction::SubPrev, "Prev page"),
                (NavAction::SubNext, "Next page"),
                (NavAction::Search, "Refresh"),
                (NavAction::Back, "Back"),
            ],
        }
    }

    pub fn pad(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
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
            Source::History => 1,
        };
        let items = ["Replays", "History"]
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

    fn render_history(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let pbs = self.results.sorted_pbs();

        let pb_label = if pbs.len() == 1 {
            "1 personal best".to_string()
        } else {
            format!("{} personal bests", pbs.len())
        };
        let sess_label = if self.results.history.len() == 1 {
            "1 recorded session".to_string()
        } else {
            format!("{} recorded sessions", self.results.history.len())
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
                            .child(format!("{pb_label} · {sess_label}")),
                    ),
            )
            .child(
                button_icon("history-refresh", icons::REFRESH, "Refresh").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.refresh(cx);
                    },
                )),
            );

        let pb_section = if pbs.is_empty() {
            panel()
                .p_4()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().text_color(theme::text()).child("No personal bests yet"))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Complete a session from Drive, Online, Career, or Events and cm-rs will parse out/race_out.json automatically."),
                )
                .into_any_element()
        } else {
            let mut rows = panel().p_2().flex().flex_col().gap_2();
            rows = rows.child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(div().w(px(140.0)).flex_shrink_0().child("Preview"))
                    .child(div().w(px(240.0)).child("Track"))
                    .child(div().flex_1().child("Car"))
                    .child(div().w(px(110.0)).child("Best lap"))
                    .child(div().w(px(130.0)).child("Date")),
            );
            for pb in pbs {
                let track = self.resolve_track(&pb.track);
                let car = self.resolve_car(&pb.car);
                let track_name = track
                    .map(|t| t.layout.name.clone())
                    .unwrap_or_else(|| pb.track.clone());
                let car_name = car
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| pb.car.clone());

                rows = rows.child(
                    div()
                        .px_2()
                        .py_2()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::raised())
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .child(
                            div()
                                .w(px(140.0))
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .child(track_thumb(track, 66.0, 37.0))
                                .child(car_thumb(car, 66.0, 37.0)),
                        )
                        .child(
                            div()
                                .w(px(240.0))
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text())
                                        .truncate()
                                        .child(track_name),
                                )
                                .when(track.is_some(), |d| {
                                    d.child(
                                        div()
                                            .text_color(theme::faint())
                                            .truncate()
                                            .child(pb.track.clone()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when_some(car_badge_opt(car, 16.0), |d, b| d.child(b))
                                .child(div().text_color(theme::muted()).truncate().child(car_name)),
                        )
                        .child(
                            div()
                                .w(px(110.0))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::ok())
                                .child(results::format_lap_ms(pb.best_lap_ms)),
                        )
                        .child(
                            div()
                                .w(px(130.0))
                                .text_color(theme::faint())
                                .child(results::format_timestamp(pb.timestamp)),
                        ),
                );
            }
            rows.into_any_element()
        };

        let history_section = if self.results.history.is_empty() {
            div().into_any_element()
        } else {
            let mut rows = panel().p_2().flex().flex_col().gap_1();
            rows = rows.child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(div().w(px(120.0)).flex_shrink_0())
                    .child(div().w(px(200.0)).child("Track"))
                    .child(div().flex_1().child("Car"))
                    .child(div().w(px(52.0)).child("Pos"))
                    .child(div().w(px(44.0)).child("Laps"))
                    .child(div().w(px(90.0)).child("Best"))
                    .child(div().w(px(92.0)).child("Source"))
                    .child(div().w(px(124.0)).child("Date")),
            );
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
                rows = rows.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .child(
                            div()
                                .w(px(120.0))
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(track_thumb(track, 56.0, 32.0))
                                .child(car_thumb(car, 56.0, 32.0)),
                        )
                        .child(
                            div()
                                .w(px(200.0))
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
                                .child(div().text_color(theme::muted()).truncate().child(car_name)),
                        )
                        .child(div().w(px(52.0)).text_color(theme::text()).child(pos))
                        .child(div().w(px(44.0)).text_color(theme::muted()).child(laps))
                        .child(div().w(px(90.0)).text_color(theme::text()).child(best))
                        .child(
                            div()
                                .w(px(92.0))
                                .flex()
                                .child(badge(format_source_label(&entry.source), BadgeTone::Neutral)),
                        )
                        .child(
                            div()
                                .w(px(124.0))
                                .text_color(theme::faint())
                                .child(results::format_timestamp(entry.timestamp)),
                        ),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(section_title("Recent sessions"))
                .child(rows)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(pb_section)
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
