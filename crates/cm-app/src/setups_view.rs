//! Car setups manager view (browse, inspect, diff, import, export, rename, delete `.ini` setups).

use std::path::PathBuf;
use std::sync::Arc;

use ac_core::{
    ini::IniFile,
    setups::{self, SetupDiffRow, SetupEntry},
};
use gpui::{
    AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

use crate::app::Content;
use crate::icons;
use crate::nav::{InputDevice, NavAction, PadKind};
use crate::text_input::TextInput;
use crate::theme;
use crate::widgets::{
    SwitchSubTab, button, button_icon, chip, danger_button, focus_ring_card_bordered, panel,
    primary_button, primary_button_icon, section_title, segmented, shorten_path, sub_tabs,
};

fn input_box(input: Entity<TextInput>) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::border_strong())
        .child(input)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    All,
    CurrentCombo,
}

pub struct SetupsView {
    pub root: PathBuf,
    content: Arc<Content>,
    active_car: Option<String>,
    active_track: Option<String>,
    entries: Vec<SetupEntry>,
    visible: Vec<usize>,
    filter: FilterMode,
    search: Entity<TextInput>,
    selected: usize,
    selected_ini: Option<IniFile>,
    compare_with: Option<usize>,
    compare_rows: Vec<SetupDiffRow>,
    confirm_delete: Option<PathBuf>,
    rename_open: bool,
    rename_input: Entity<TextInput>,
    import_open: bool,
    import_path: Entity<TextInput>,
    import_car: Entity<TextInput>,
    import_track: Entity<TextInput>,
    import_name: Entity<TextInput>,
    status: Option<(String, bool)>,
    input_device: InputDevice,
    connected_pad: Option<PadKind>,
    scroll: ScrollHandle,
}

impl SetupsView {
    pub fn new(
        root: PathBuf,
        content: Arc<Content>,
        active_car: Option<String>,
        active_track: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Filter setups…", ""));
        let rename_input = cx.new(|cx| TextInput::new(cx, "New setup name", ""));
        let import_path = cx.new(|cx| TextInput::new(cx, "/path/to/setup.ini", ""));
        let car_default = active_car.clone().unwrap_or_default();
        let track_default = active_track.clone().unwrap_or_else(|| "generic".into());
        let import_car = cx.new(|cx| TextInput::new(cx, "car folder id", car_default));
        let import_track = cx.new(|cx| TextInput::new(cx, "track id or generic", track_default));
        let import_name = cx.new(|cx| TextInput::new(cx, "Optional name", ""));

        cx.observe(&search, |this, _, cx| {
            this.refilter(cx);
        })
        .detach();

        let mut view = Self {
            root,
            content,
            active_car,
            active_track,
            entries: Vec::new(),
            visible: Vec::new(),
            filter: FilterMode::All,
            search,
            selected: 0,
            selected_ini: None,
            compare_with: None,
            compare_rows: Vec::new(),
            confirm_delete: None,
            rename_open: false,
            rename_input,
            import_open: false,
            import_path,
            import_car,
            import_track,
            import_name,
            status: None,
            input_device: InputDevice::default(),
            connected_pad: None,
            scroll: ScrollHandle::new(),
        };
        view.refresh(cx);
        view
    }

    pub fn set_content(&mut self, content: Arc<Content>, cx: &mut Context<Self>) {
        self.content = content;
        cx.notify();
    }

    pub fn set_active_combo(
        &mut self,
        car: Option<String>,
        track: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.active_car != car || self.active_track != track;
        self.active_car = car;
        self.active_track = track;
        if changed {
            if !self.import_open {
                let car_text = self.active_car.clone().unwrap_or_default();
                let track_text = self.active_track.clone().unwrap_or_else(|| "generic".into());
                self.import_car.update(cx, |i, cx| i.set_text(car_text, cx));
                self.import_track.update(cx, |i, cx| i.set_text(track_text, cx));
            }
            self.refilter(cx);
        }
    }

    /// Focuses the setups manager on a specific `(car_id, track_id)` combo (e.g. from a PB row)
    /// and selects `setup_path` when present.
    pub fn focus_combo(
        &mut self,
        car_id: String,
        track_id: String,
        setup_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.entries = setups::list_all(&self.root);
        self.active_car = Some(car_id.clone());
        self.active_track = Some(track_id.clone());
        self.filter = FilterMode::CurrentCombo;
        self.compare_with = None;
        self.compare_rows.clear();
        self.confirm_delete = None;
        self.rename_open = false;
        self.import_open = false;
        self.search.update(cx, |i, cx| i.set_text("", cx));
        self.import_car.update(cx, |i, cx| i.set_text(car_id, cx));
        self.import_track.update(cx, |i, cx| i.set_text(track_id, cx));
        self.refilter(cx);
        if let Some(target) = setup_path
            && let Some(pos) = self
                .visible
                .iter()
                .position(|&ix| self.entries[ix].path == target)
        {
            self.selected = pos;
        } else {
            self.selected = 0;
        }
        self.load_selected_ini();
        cx.notify();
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

    pub fn hints(&self) -> Vec<(NavAction, &'static str)> {
        let mut h = vec![
            (NavAction::SubPrev, "Prev page"),
            (NavAction::SubNext, "Next page"),
        ];
        if !self.visible.is_empty() {
            h.push((NavAction::Up, "Select"));
        }
        h.push((NavAction::Secondary, "Refresh"));
        h.push((NavAction::Back, "Back"));
        h
    }

    pub fn handle_nav(&mut self, action: NavAction, cx: &mut Context<Self>) -> bool {
        match action {
            NavAction::Up => {
                if self.selected > 0 {
                    self.select_visible(self.selected - 1, cx);
                }
                true
            }
            NavAction::Down => {
                if self.selected + 1 < self.visible.len() {
                    self.select_visible(self.selected + 1, cx);
                }
                true
            }
            NavAction::Secondary => {
                self.refresh(cx);
                true
            }
            NavAction::Back => {
                if self.import_open {
                    self.import_open = false;
                    cx.notify();
                    true
                } else if self.rename_open {
                    self.rename_open = false;
                    cx.notify();
                    true
                } else if self.compare_with.is_some() {
                    self.compare_with = None;
                    self.compare_rows.clear();
                    cx.notify();
                    true
                } else if self.confirm_delete.is_some() {
                    self.confirm_delete = None;
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let prev_path = self.selected_entry().map(|e| e.path.clone());
        self.entries = setups::list_all(&self.root);
        self.compare_with = None;
        self.compare_rows.clear();
        self.confirm_delete = None;
        self.refilter(cx);
        if let Some(prev) = prev_path
            && let Some(pos) = self
                .visible
                .iter()
                .position(|&ix| self.entries[ix].path == prev)
        {
            self.selected = pos;
        }
        self.load_selected_ini();
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).text().trim().to_lowercase();
        let active_car = self.active_car.as_deref().map(|s| s.to_ascii_lowercase());
        let active_track = self.active_track.as_deref().map(|s| s.to_ascii_lowercase());

        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| match self.filter {
                FilterMode::All => true,
                FilterMode::CurrentCombo => {
                    let car_ok = active_car
                        .as_deref()
                        .is_none_or(|c| e.car_id.to_ascii_lowercase() == c);
                    let track_ok = active_track.as_deref().is_none_or(|t| {
                        e.is_generic() || e.track_id.to_ascii_lowercase() == t
                    });
                    car_ok && track_ok
                }
            })
            .filter(|(_, e)| {
                if q.is_empty() {
                    return true;
                }
                let hay = format!("{} {} {}", e.name, e.car_id, e.track_id).to_lowercase();
                q.split_whitespace().all(|w| hay.contains(w))
            })
            .map(|(i, _)| i)
            .collect();

        if self.visible.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.visible.len() {
            self.selected = self.visible.len() - 1;
        }
        self.load_selected_ini();
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&SetupEntry> {
        let ix = *self.visible.get(self.selected)?;
        self.entries.get(ix)
    }

    fn select_visible(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.selected = pos.min(self.visible.len().saturating_sub(1));
        self.confirm_delete = None;
        self.rename_open = false;
        self.compare_with = None;
        self.compare_rows.clear();
        self.scroll.scroll_to_item(self.selected);
        self.load_selected_ini();
        cx.notify();
    }

    fn load_selected_ini(&mut self) {
        self.selected_ini = self
            .selected_entry()
            .and_then(|e| setups::read_ini(&e.path).ok());
    }

    fn set_status(&mut self, msg: impl Into<String>, err: bool, cx: &mut Context<Self>) {
        self.status = Some((msg.into(), err));
        cx.notify();
    }

    fn car_label(&self, car_id: &str) -> String {
        self.content
            .cars
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(car_id))
            .map(|c| c.name.clone())
            .unwrap_or_else(|| car_id.to_owned())
    }

    fn track_label(&self, track_id: &str) -> String {
        if track_id.eq_ignore_ascii_case("generic") {
            return "Generic".into();
        }
        self.content
            .tracks
            .iter()
            .find(|t| t.track_id.eq_ignore_ascii_case(track_id))
            .map(|t| t.layout.name.clone())
            .unwrap_or_else(|| track_id.to_owned())
    }

    fn toggle_compare(&mut self, other_ix: usize, cx: &mut Context<Self>) {
        if self.compare_with == Some(other_ix) {
            self.compare_with = None;
            self.compare_rows.clear();
            cx.notify();
            return;
        }
        let Some(left) = self.selected_ini.as_ref() else {
            return;
        };
        let Some(other) = self.entries.get(other_ix) else {
            return;
        };
        match setups::read_ini(&other.path) {
            Ok(right) => {
                self.compare_rows = setups::diff_setups(left, &right);
                self.compare_with = Some(other_ix);
                cx.notify();
            }
            Err(e) => self.set_status(format!("Couldn't read setup: {e:#}"), true, cx),
        }
    }

    fn export_selected(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let base = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let dest_dir = base.join("cm-rs-setups");
        match setups::export_setup(&entry, &dest_dir) {
            Ok(path) => self.set_status(format!("Exported to {}", path.display()), false, cx),
            Err(e) => self.set_status(format!("Export failed: {e:#}"), true, cx),
        }
    }

    fn submit_import(&mut self, cx: &mut Context<Self>) {
        let raw_path = self.import_path.read(cx).text().trim().to_owned();
        let car_id = self.import_car.read(cx).text().trim().to_owned();
        let track_id = self.import_track.read(cx).text().trim().to_owned();
        let name = self.import_name.read(cx).text().trim().to_owned();
        if raw_path.is_empty() {
            return self.set_status("Enter the path to a .ini setup file.", true, cx);
        }
        if car_id.is_empty() {
            return self.set_status("Enter a car folder id.", true, cx);
        }
        let source = PathBuf::from(raw_path);
        match setups::import_setup(
            &self.root,
            &source,
            &car_id,
            if track_id.is_empty() { "generic" } else { &track_id },
            (!name.is_empty()).then_some(name.as_str()),
        ) {
            Ok(dest) => {
                self.import_open = false;
                self.import_path.update(cx, |i, cx| i.set_text("", cx));
                self.import_name.update(cx, |i, cx| i.set_text("", cx));
                self.refresh(cx);
                if let Some(pos) = self
                    .visible
                    .iter()
                    .position(|&ix| self.entries[ix].path == dest)
                {
                    self.select_visible(pos, cx);
                }
                self.set_status(format!("Imported {}", dest.display()), false, cx);
            }
            Err(e) => self.set_status(format!("Import failed: {e:#}"), true, cx),
        }
    }

    fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let new_name = self.rename_input.read(cx).text().trim().to_owned();
        if new_name.is_empty() {
            return self.set_status("Enter a new setup name.", true, cx);
        }
        match setups::rename_setup(&entry, &new_name) {
            Ok(dest) => {
                self.rename_open = false;
                self.refresh(cx);
                if let Some(pos) = self
                    .visible
                    .iter()
                    .position(|&ix| self.entries[ix].path == dest)
                {
                    self.select_visible(pos, cx);
                }
                self.set_status(format!("Renamed to {new_name}"), false, cx);
            }
            Err(e) => self.set_status(format!("Rename failed: {e:#}"), true, cx),
        }
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if self.confirm_delete.as_ref() != Some(&entry.path) {
            self.confirm_delete = Some(entry.path);
            cx.notify();
            return;
        }
        match setups::delete_setup(&entry) {
            Ok(()) => {
                self.confirm_delete = None;
                self.refresh(cx);
                self.set_status(format!("Deleted {}", entry.name), false, cx);
            }
            Err(e) => self.set_status(format!("Delete failed: {e:#}"), true, cx),
        }
    }
}

impl EventEmitter<SwitchSubTab> for SetupsView {}

impl Render for SetupsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shows_focus = self.input_device.shows_focus();
        let setups_root = setups::setups_dir(&self.root);
        let pad_label = |a: NavAction| self.connected_pad.map(|p| p.input_device().label(a));

        let garage_sub_tabs = sub_tabs(
            ["Cars", "Setups"]
                .into_iter()
                .enumerate()
                .map(|(i, lbl)| {
                    chip(("garage-subtab", i), lbl, i == 1)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SwitchSubTab(i))))
                })
                .collect(),
            pad_label(NavAction::SubPrev),
            pad_label(NavAction::SubNext),
        );

        let setup_count = if self.entries.len() == 1 {
            "1 setup file".to_string()
        } else {
            format!("{} setup files", self.entries.len())
        };
        let toolbar = div()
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
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Garage"))
                            .child(garage_sub_tabs),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(setup_count)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(segmented(vec![
                        chip("setups-all", "All setups", self.filter == FilterMode::All)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter = FilterMode::All;
                                this.refilter(cx);
                            })),
                        chip(
                            "setups-combo",
                            "This car + track",
                            self.filter == FilterMode::CurrentCombo,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter = FilterMode::CurrentCombo;
                            this.refilter(cx);
                        })),
                    ]))
                    .child(div().w(px(210.)).child(input_box(self.search.clone())))
                    .child(
                        button_icon(
                            "setups-import-toggle",
                            icons::UPLOAD,
                            if self.import_open { "Close" } else { "Import .ini" },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.import_open = !this.import_open;
                            cx.notify();
                        })),
                    )
                    .child(
                        button_icon("setups-refresh", icons::REFRESH, "Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            );

        let import_drawer = self.import_open.then(|| {
            panel()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(section_title("Import .ini setup"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(input_box(self.import_path.clone())))
                        .child(div().w(px(160.)).child(input_box(self.import_car.clone())))
                        .child(div().w(px(150.)).child(input_box(self.import_track.clone())))
                        .child(div().w(px(150.)).child(input_box(self.import_name.clone())))
                        .child(
                            primary_button("setups-import-go", "Import")
                                .on_click(cx.listener(|this, _, _, cx| this.submit_import(cx))),
                        ),
                )
        });

        let status_bar = self.status.as_ref().map(|(msg, err)| {
            div()
                .text_xs()
                .text_color(if *err { theme::error() } else { theme::muted() })
                .child(msg.clone())
        });

        let list_body = if self.visible.is_empty() {
            let empty_msg = if self.entries.is_empty() {
                match setups_root {
                    Some(dir) => format!(
                        "No .ini setups found in {}. Save one in-game or click Import .ini.",
                        shorten_path(&dir)
                    ),
                    None => "Couldn't locate Assetto Corsa Documents/setups folder.".into(),
                }
            } else {
                "No setups match the current filter.".into()
            };
            div()
                .p_4()
                .text_sm()
                .text_color(theme::muted())
                .child(empty_msg)
                .into_any_element()
        } else {
            let items: Vec<_> = self
                .visible
                .iter()
                .enumerate()
                .map(|(pos, &ix)| {
                    let e = &self.entries[ix];
                    let active = pos == self.selected;
                    let car_name = self.car_label(&e.car_id);
                    let track_name = self.track_label(&e.track_id);
                    focus_ring_card_bordered(
                        div()
                            .id(("setup-row", pos))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2p5()
                            .rounded(px(theme::RADIUS_MD))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::active_pill()))
                            .when(!active, |d| {
                                d.bg(theme::surface()).hover(|s| s.bg(theme::raised()))
                            }),
                        shows_focus && active,
                        if active {
                            theme::active_pill_border()
                        } else {
                            theme::border()
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_visible(pos, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(e.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .child(setups::format_size(e.size_bytes)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .truncate()
                            .child(format!("{car_name} · {track_name}")),
                    )
                })
                .collect();
            div()
                .id("setups-list")
                .flex()
                .flex_col()
                .gap_1p5()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .h_full()
                .children(items)
                .into_any_element()
        };

        let inspector = match self.selected_entry().cloned() {
            None => panel()
                .flex_1()
                .h_full()
                .p_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Select a setup to inspect, compare, or export."),
                )
                .into_any_element(),
            Some(entry) => {
                let is_confirming = self.confirm_delete.as_ref() == Some(&entry.path);
                let car_name = self.car_label(&entry.car_id);
                let track_name = self.track_label(&entry.track_id);
                let same_car_others: Vec<(usize, String)> = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| {
                        e.car_id.eq_ignore_ascii_case(&entry.car_id) && e.path != entry.path
                    })
                    .map(|(ix, e)| (ix, format!("{} ({})", e.name, e.track_id)))
                    .take(6)
                    .collect();

                let rename_seed = entry.name.clone();
                let actions = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button_icon("setup-export", icons::DOWNLOAD, "Export .ini")
                            .on_click(cx.listener(|this, _, _, cx| this.export_selected(cx))),
                    )
                    .child(
                        button("setup-rename-toggle", "Rename").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.rename_open = !this.rename_open;
                                if this.rename_open {
                                    let current = rename_seed.clone();
                                    this.rename_input
                                        .update(cx, |i, cx| i.set_text(current, cx));
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        danger_button(
                            "setup-delete",
                            if is_confirming {
                                "Confirm delete"
                            } else {
                                "Delete"
                            },
                            is_confirming,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
                    );

                let rename_row = self.rename_open.then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(260.)).child(input_box(self.rename_input.clone())))
                        .child(
                            primary_button_icon("setup-rename-save", icons::SAVE, "Save", None)
                                .on_click(cx.listener(|this, _, _, cx| this.submit_rename(cx))),
                        )
                        .child(button("setup-rename-cancel", "Cancel").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.rename_open = false;
                                cx.notify();
                            },
                        )))
                });

                let compare_bar = (!same_car_others.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::faint())
                                .child("Compare:"),
                        )
                        .children(same_car_others.into_iter().map(|(ix, label)| {
                            chip(
                                ("setup-cmp", ix),
                                label,
                                self.compare_with == Some(ix),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_compare(ix, cx);
                            }))
                        }))
                });

                let body = if let Some(other_ix) = self.compare_with {
                    let other_name = self
                        .entries
                        .get(other_ix)
                        .map(|e| e.name.clone())
                        .unwrap_or_default();
                    if self.compare_rows.is_empty() {
                        div()
                            .text_sm()
                            .text_color(theme::muted())
                            .child(format!("Identical to {other_name}."))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::faint())
                                    .child(div().w(px(220.)).child("Section / Key"))
                                    .child(div().flex_1().child(entry.name.clone()))
                                    .child(div().flex_1().child(other_name)),
                            )
                            .children(self.compare_rows.iter().map(|r| {
                                div()
                                    .flex()
                                    .gap_2()
                                    .py_0p5()
                                    .border_b_1()
                                    .border_color(theme::border())
                                    .text_xs()
                                    .child(
                                        div()
                                            .w(px(220.))
                                            .text_color(theme::muted())
                                            .truncate()
                                            .child(format!("{}.{}", r.section, r.key)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(r.left.clone().unwrap_or_else(|| "-".into())),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_color(theme::accent_text())
                                            .child(r.right.clone().unwrap_or_else(|| "-".into())),
                                    )
                            }))
                            .into_any_element()
                    }
                } else {
                    match &self.selected_ini {
                        Some(ini) => div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .children(ini.sections().iter().enumerate().map(|(si, s)| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .when(si > 0, |d| {
                                        d.pt_2p5().border_t_1().border_color(theme::divider())
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text())
                                            .child(s.name.clone()),
                                    )
                                    .children(s.entries().map(|(k, v)| {
                                        div()
                                            .flex()
                                            .gap_2()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .w(px(180.))
                                                    .text_color(theme::muted())
                                                    .truncate()
                                                    .child(k.to_owned()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_color(theme::text())
                                                    .child(v.to_owned()),
                                            )
                                    }))
                            }))
                            .into_any_element(),
                        None => div()
                            .text_sm()
                            .text_color(theme::error())
                            .child("Couldn't parse setup INI.")
                            .into_any_element(),
                    }
                };

                panel()
                    .id("setup-inspector")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::muted())
                                    .child(format!(
                                        "{car_name} · {track_name} · {} sections · {}",
                                        entry.sections_count,
                                        setups::format_size(entry.size_bytes)
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::faint())
                                    .truncate()
                                    .child(shorten_path(&entry.path)),
                            ),
                    )
                    .child(actions)
                    .children(rename_row)
                    .children(compare_bar)
                    .child(body)
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .p_4()
            .child(toolbar)
            .children(import_drawer)
            .children(status_bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .child(div().w(px(320.)).flex_shrink_0().h_full().child(list_body))
                    .child(inspector),
            )
    }
}
