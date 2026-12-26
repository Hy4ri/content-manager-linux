//! Python and Lua apps manager under the Mods tab:
//! lists apps in `apps/python/` (toggling `ACTIVE=1/0` in `python.ini`) and
//! `apps/lua/` <-> `apps/lua-off/`, with search, filters, open folder, and delete.

use std::path::PathBuf;

use ac_core::apps::{self, AppKind, InstalledApp};
use ac_core::mods;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, Render, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use crate::icons;
use crate::nav::{InputDevice, NavAction, PadKind};
use crate::text_input::TextInput;
use crate::theme;
use crate::widgets::{
    BadgeTone, SwitchSubTab, badge, button, button_icon_pad, button_pad, chip, danger_button,
    focus_ring_card, panel, picture, primary_button, segmented, shorten_path, sub_tabs,
};

const MAX_W: f32 = theme::CONTENT_MAX_W;
const ROW_H: f32 = 76.;
const ROW_GAP: f32 = 8.;

impl EventEmitter<SwitchSubTab> for AppsView {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppsTarget {
    Browser,
    Install,
}

/// Emitted from empty-state CTAs to jump to Get mods or Install.
pub struct AppsNavigate(pub AppsTarget);
impl EventEmitter<AppsNavigate> for AppsView {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppFilter {
    All,
    Python,
    Lua,
    Enabled,
    Disabled,
}

impl AppFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Python,
        Self::Lua,
        Self::Enabled,
        Self::Disabled,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Python => "Python",
            Self::Lua => "Lua",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::All => Self::Python,
            Self::Python => Self::Lua,
            Self::Lua => Self::Enabled,
            Self::Enabled => Self::Disabled,
            Self::Disabled => Self::All,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct AppKey {
    kind: AppKind,
    id: String,
    enabled: bool,
}

impl AppKey {
    fn of(a: &InstalledApp) -> Self {
        Self {
            kind: a.kind,
            id: a.id.clone(),
            enabled: a.enabled,
        }
    }
}

pub struct AppsView {
    pub root: PathBuf,
    apps: Vec<InstalledApp>,
    visible: Vec<usize>,
    python_ini_path: Option<PathBuf>,
    filter: AppFilter,
    search: Entity<TextInput>,
    selected: usize,
    scroll: UniformListScrollHandle,
    confirm_delete: Option<AppKey>,
    loading: bool,
    working: bool,
    scan_gen: u64,
    input_device: InputDevice,
    connected_pad: Option<PadKind>,
    warning: Option<String>,
    message: Option<(String, bool)>,
}

impl AppsView {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Search Python & Lua apps…", ""));
        cx.observe(&search, |this, _, cx| {
            this.confirm_delete = None;
            this.refilter(cx);
        })
        .detach();
        let mut view = Self {
            root,
            apps: Vec::new(),
            visible: Vec::new(),
            python_ini_path: None,
            filter: AppFilter::All,
            search,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            confirm_delete: None,
            loading: false,
            working: false,
            scan_gen: 0,
            input_device: InputDevice::Mouse,
            connected_pad: None,
            warning: None,
            message: None,
        };
        view.refresh(cx);
        view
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

    fn shows_focus(&self) -> bool {
        self.input_device != InputDevice::Mouse
    }

    fn pad_label(&self, action: NavAction) -> Option<&'static str> {
        self.connected_pad.map(|pad| pad.label(action))
    }

    pub fn is_text_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.search.read(cx).is_focused(window)
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.scan_gen = self.scan_gen.wrapping_add(1);
        let generation = self.scan_gen;
        let root = self.root.clone();
        self.loading = true;
        self.confirm_delete = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { apps::scan(&root) })
                .await;
            this.update(cx, |this, cx| {
                if this.scan_gen != generation {
                    return;
                }
                this.loading = false;
                this.apps = result.apps;
                this.python_ini_path = result.python_ini_path;
                this.warning = result.warning;
                this.refilter(cx);
            })
            .ok();
        })
        .detach();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_ascii_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        self.visible = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                let kind_ok = match self.filter {
                    AppFilter::All => true,
                    AppFilter::Python => a.kind == AppKind::Python,
                    AppFilter::Lua => a.kind == AppKind::Lua,
                    AppFilter::Enabled => a.enabled,
                    AppFilter::Disabled => !a.enabled,
                };
                if !kind_ok {
                    return false;
                }
                terms.iter().all(|t| a.search_text.contains(t))
            })
            .map(|(i, _)| i)
            .collect();
        if self.visible.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.visible.len() {
            self.selected = self.visible.len() - 1;
        }
        cx.notify();
    }

    fn toggle_enabled(&mut self, item_idx: usize, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(app) = self.apps.get(item_idx) else {
            return;
        };
        let root = self.root.clone();
        let kind = app.kind;
        let id = app.id.clone();
        let name = app.name.clone();
        let enable = !app.enabled;
        self.working = true;
        self.confirm_delete = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { apps::set_enabled(&root, kind, &id, enable) })
                .await;
            this.update(cx, |this, cx| {
                this.working = false;
                match res {
                    Ok(()) => {
                        let verb = if enable { "Enabled" } else { "Disabled" };
                        let note = if kind == AppKind::Python {
                            format!("{verb} {name} in python.ini.")
                        } else {
                            format!("{verb} {name}.")
                        };
                        this.message = Some((note, false));
                        this.refresh(cx);
                    }
                    Err(e) => {
                        this.message = Some((format!("{e:#}"), true));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn delete_item(&mut self, item_idx: usize, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(app) = self.apps.get(item_idx) else {
            return;
        };
        if app.stock {
            self.message = Some(("Built-in Kunos apps cannot be deleted.".into(), true));
            cx.notify();
            return;
        }
        let key = AppKey::of(app);
        if self.confirm_delete.as_ref() != Some(&key) {
            self.confirm_delete = Some(key);
            cx.notify();
            return;
        }
        let root = self.root.clone();
        let kind = app.kind;
        let id = app.id.clone();
        let name = app.name.clone();
        let enabled = app.enabled;
        self.working = true;
        self.confirm_delete = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { apps::delete_app(&root, kind, &id, enabled) })
                .await;
            this.update(cx, |this, cx| {
                this.working = false;
                match res {
                    Ok(()) => {
                        this.message = Some((format!("Deleted {name}."), false));
                        this.refresh(cx);
                    }
                    Err(e) => {
                        this.message = Some((format!("Delete failed: {e:#}"), true));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_item_folder(&mut self, item_idx: usize, cx: &mut Context<Self>) {
        let Some(app) = self.apps.get(item_idx) else {
            return;
        };
        if let Err(e) = mods::open_folder(&app.dir) {
            self.message = Some((format!("{e:#}"), true));
            cx.notify();
        }
    }

    fn open_python_ini_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.python_ini_path.as_ref().and_then(|p| p.parent()) else {
            self.message = Some((
                "AC cfg folder not found; launch Assetto Corsa once first.".into(),
                true,
            ));
            cx.notify();
            return;
        };
        if let Err(e) = mods::open_folder(dir) {
            self.message = Some((format!("{e:#}"), true));
            cx.notify();
        }
    }

    pub fn pad(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        match name {
            "DPAD_UP" => {
                if !self.visible.is_empty() && self.selected > 0 {
                    self.selected -= 1;
                    self.confirm_delete = None;
                    self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
                    cx.notify();
                }
                true
            }
            "DPAD_DOWN" => {
                if !self.visible.is_empty() && self.selected + 1 < self.visible.len() {
                    self.selected += 1;
                    self.confirm_delete = None;
                    self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
                    cx.notify();
                }
                true
            }
            "A" => {
                if let Some(&idx) = self.visible.get(self.selected) {
                    self.toggle_enabled(idx, cx);
                }
                true
            }
            "X" => {
                self.filter = self.filter.next();
                self.confirm_delete = None;
                self.refilter(cx);
                true
            }
            "Y" => {
                self.refresh(cx);
                true
            }
            "B" if self.confirm_delete.is_some() => {
                self.confirm_delete = None;
                cx.notify();
                true
            }
            "B" => false,
            _ => false,
        }
    }

    fn summary_counts(&self) -> (usize, usize, usize, usize) {
        let mut py_total = 0;
        let mut py_on = 0;
        let mut lua_total = 0;
        let mut lua_on = 0;
        for a in &self.apps {
            match a.kind {
                AppKind::Python => {
                    py_total += 1;
                    if a.enabled {
                        py_on += 1;
                    }
                }
                AppKind::Lua => {
                    lua_total += 1;
                    if a.enabled {
                        lua_on += 1;
                    }
                }
            }
        }
        (py_total, py_on, lua_total, lua_on)
    }

    fn render_row(
        &self,
        vis_idx: usize,
        item_idx: usize,
        text_max_w: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = &self.apps[item_idx];
        let focused = self.shows_focus() && vis_idx == self.selected;
        let key = AppKey::of(app);
        let confirming = self.confirm_delete.as_ref() == Some(&key);

        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(desc) = &app.description {
            meta_parts.push(desc.clone());
        } else {
            meta_parts.push(app.id.clone());
        }
        if let Some(author) = &app.author {
            meta_parts.push(format!("by {author}"));
        }
        if app.description.is_some() && app.name != app.id {
            meta_parts.push(app.id.clone());
        }
        meta_parts.push(mods::format_size(app.size_bytes));
        let meta_line: SharedString = meta_parts.join(" · ").into();

        let mut actions = div().flex().items_center().gap_2().flex_shrink_0();
        if confirming {
            actions = actions
                .child(
                    danger_button(("app-confirm-del", item_idx), "Confirm delete", true)
                        .when(self.working, |d| d.opacity(0.6))
                        .when(!self.working, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_item(item_idx, cx);
                            }))
                        }),
                )
                .child(
                    button_pad(
                        ("app-cancel-del", item_idx),
                        "Cancel",
                        (vis_idx == self.selected)
                            .then(|| self.pad_label(NavAction::Back))
                            .flatten(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_delete = None;
                        cx.notify();
                    })),
                );
        } else {
            let toggle_label = if app.enabled { "Disable" } else { "Enable" };
            let is_sel = vis_idx == self.selected;
            let py_blocked = app.kind == AppKind::Python && self.python_ini_path.is_none();
            actions = actions
                .child(
                    button_pad(
                        ("app-toggle", item_idx),
                        toggle_label,
                        is_sel.then(|| self.pad_label(NavAction::Confirm)).flatten(),
                    )
                    .when(self.working || py_blocked, |d| d.opacity(0.55))
                    .when(!self.working && !py_blocked, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_enabled(item_idx, cx);
                        }))
                    }),
                )
                .child(
                    button_icon_pad(
                        ("app-folder", item_idx),
                        icons::FOLDER,
                        "Folder",
                        None,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_item_folder(item_idx, cx);
                    })),
                );
            if !app.stock {
                actions = actions.child(
                    danger_button(("app-delete", item_idx), "Delete", false)
                        .when(self.working, |d| d.opacity(0.6))
                        .when(!self.working, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_item(item_idx, cx);
                            }))
                        }),
                );
            }
        }

        let icon_box = if app.icon.is_some() {
            div()
                .size(px(44.))
                .flex_shrink_0()
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg())
                .border_1()
                .border_color(theme::border())
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(picture(app.icon.clone(), 44.))
        } else {
            div()
                .size(px(44.))
                .flex_shrink_0()
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    icons::icon(
                        if app.kind == AppKind::Python {
                            icons::SLIDERS
                        } else {
                            icons::WRENCH
                        },
                        18.,
                    )
                    .text_color(if app.enabled {
                        theme::text()
                    } else {
                        theme::muted()
                    }),
                )
        };

        let title_w = (text_max_w - 200.).max(140.);
        let row = div()
            .id(("app-row", item_idx))
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .when(!app.enabled, |d| d.opacity(0.72))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = vis_idx;
                cx.notify();
            }))
            .child(icon_box)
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
                            .child(
                                div()
                                    .max_w(px(title_w))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text())
                                    .truncate()
                                    .child(app.name.clone()),
                            )
                            .child(badge(app.kind.label(), BadgeTone::Neutral))
                            .child(if app.enabled {
                                badge("Enabled", BadgeTone::Ok)
                            } else {
                                badge("Disabled", BadgeTone::Warn)
                            })
                            .when(app.stock, |d| d.child(badge("Kunos", BadgeTone::Neutral)))
                            .when_some(app.version.clone(), |d, v| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::faint())
                                        .child(format!("v{v}")),
                                )
                            })
                            .when(!app.entry_present, |d| {
                                d.child(badge("Missing entry", BadgeTone::Warn))
                            }),
                    )
                    .child(
                        div()
                            .w(px(text_max_w))
                            .text_xs()
                            .text_color(theme::muted())
                            .truncate()
                            .child(meta_line),
                    ),
            )
            .child(actions);

        div()
            .pb(px(ROW_GAP))
            .w_full()
            .child(focus_ring_card(row, focused))
            .into_any_element()
    }
}

impl Render for AppsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp_w = f32::from(window.viewport_size().width);
        let col_w = (vp_w - 32.).clamp(520., MAX_W);
        // Row inner width minus icon (44), gaps (24), padding (24), and action buttons (~260).
        let text_max_w = (col_w - 372.).max(180.);

        let (py_total, py_on, lua_total, lua_on) = self.summary_counts();

        let summary: SharedString = if self.loading {
            "Scanning apps/python and apps/lua…".into()
        } else {
            let mut parts = vec![
                format!("{py_total} Python ({py_on} enabled)"),
                format!("{lua_total} Lua ({lua_on} enabled)"),
            ];
            if let Some(ini) = &self.python_ini_path {
                parts.push(shorten_path(ini));
            }
            parts.join(" · ").into()
        };

        let mods_sub_tabs = sub_tabs(
            ["Get mods", "Install", "Installed", "Apps"]
                .into_iter()
                .enumerate()
                .map(|(i, lbl)| {
                    chip(("apps-subtab", i), lbl, i == 3)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SwitchSubTab(i))))
                })
                .collect(),
            self.pad_label(NavAction::SubPrev),
            self.pad_label(NavAction::SubNext),
        );

        let header = div()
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
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Mods"))
                            .child(mods_sub_tabs),
                    )
                    .child(
                        div()
                            .w(px((col_w - 260.).max(220.)))
                            .text_xs()
                            .text_color(theme::muted())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_middle()
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .when(self.python_ini_path.is_some(), |d| {
                        d.child(
                            button_icon_pad("apps-open-cfg", icons::FOLDER, "python.ini", None)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_python_ini_folder(cx);
                                })),
                        )
                    })
                    .child(
                        button_icon_pad(
                            "apps-refresh",
                            icons::REFRESH,
                            "Refresh",
                            self.pad_label(NavAction::Search),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            );

        let filters_row = segmented(
            AppFilter::ALL
                .into_iter()
                .enumerate()
                .map(|(i, f)| {
                    chip(("apps-filter", i), f.label(), self.filter == f).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.filter = f;
                            this.confirm_delete = None;
                            this.refilter(cx);
                        },
                    ))
                })
                .collect(),
        );

        let toolbar = panel()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(filters_row)
            .child(div().w(px(260.)).child(self.search.clone()));

        let banner = self
            .message
            .clone()
            .or_else(|| self.warning.clone().map(|w| (w, true)));

        let body: AnyElement = if self.loading && self.apps.is_empty() {
            panel()
                .p_6()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme::muted())
                .child("Scanning installed Python and Lua apps…")
                .into_any_element()
        } else if self.visible.is_empty() {
            let has_filter =
                self.filter != AppFilter::All || !self.search.read(cx).text().trim().is_empty();
            panel()
                .p_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .child(if has_filter {
                            "No apps match your filter"
                        } else {
                            "No Python or Lua apps installed yet"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(if has_filter {
                            "Try clearing the search query or switching to All."
                        } else {
                            "Drop a Python or Lua app archive onto this window or install one from Mods > Install."
                        }),
                )
                .child(if has_filter {
                    button("apps-clear-filters", "Clear filters")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter = AppFilter::All;
                            this.search.update(cx, |s, cx| s.set_text("", cx));
                            this.refilter(cx);
                        }))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            primary_button("apps-empty-install", "Install archive").on_click(
                                cx.listener(|_, _, _, cx| {
                                    cx.emit(AppsNavigate(AppsTarget::Install));
                                }),
                            ),
                        )
                        .child(
                            button("apps-empty-browser", "Browse mods").on_click(cx.listener(
                                |_, _, _, cx| {
                                    cx.emit(AppsNavigate(AppsTarget::Browser));
                                },
                            )),
                        )
                        .into_any_element()
                })
                .into_any_element()
        } else {
            let count = self.visible.len();
            uniform_list(
                "installed-apps-list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    range
                        .map(|vis_idx| {
                            let item_idx = this.visible[vis_idx];
                            this.render_row(vis_idx, item_idx, text_max_w, cx)
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .size_full()
            .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p_4()
            .child(
                div()
                    .w(px(col_w))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(header)
                    .child(toolbar)
                    .when_some(banner, |d, (text, is_err)| {
                        d.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(theme::RADIUS_SM))
                                .border_1()
                                .border_color(if is_err { theme::error() } else { theme::ok() })
                                .bg(theme::surface())
                                .text_sm()
                                .text_color(if is_err { theme::error() } else { theme::ok() })
                                .child(text),
                        )
                    })
                    .child(body),
            )
    }
}
