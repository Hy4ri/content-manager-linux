//! Multi-car AI grid editor sheet for Quick Drive (Track Day, Race, Race Weekend, Drag).

use std::collections::BTreeSet;

use ac_core::content::Car;
use ac_core::race::{self, Opponent};
use gpui::{Context, Div, FontWeight, Stateful, Window, div, prelude::*, px};

use crate::app::{CmApp, ModeKind, PickerKind};
use crate::icons;
use crate::nav::NavAction;
use crate::theme;
use crate::widgets::{
    BadgeTone, badge, button, button_icon, focus_ring, group_card, hint, hint_bar, icon_button,
    icon_button_tinted, panel, picture, primary_button_icon,
};

const MAX_GRID_OPPONENTS: usize = 40;

impl CmApp {
    /// Effective number of AI opponents for the current mode and grid state.
    pub(crate) fn effective_opponent_count(&self) -> u32 {
        match self.mode {
            ModeKind::Practice | ModeKind::Hotlap | ModeKind::Drift => 0,
            ModeKind::Drag => {
                if self.custom_grid {
                    self.custom_opponents.len().min(1) as u32
                } else {
                    1
                }
            }
            ModeKind::TrackDay | ModeKind::Race | ModeKind::RaceWeekend => {
                if self.custom_grid {
                    self.custom_opponents.len() as u32
                } else {
                    self.opponents
                }
            }
        }
    }

    /// Short summary string shown on the Quick Drive `AI grid` row.
    pub(crate) fn grid_summary(&self) -> String {
        if self.mode == ModeKind::Drag {
            if self.custom_grid
                && let Some(opp) = self.custom_opponents.first()
            {
                let name = self
                    .content
                    .cars
                    .iter()
                    .find(|c| c.id == opp.car_id)
                    .map(|c| c.name.as_str())
                    .unwrap_or(&opp.car_id);
                return name.to_owned();
            }
            return "Auto · same car".into();
        }
        if !self.custom_grid {
            return format!("Auto · {} same car", self.opponents);
        }
        let n = self.custom_opponents.len();
        if n == 0 {
            return "Empty grid".into();
        }
        let models: BTreeSet<&str> = self
            .custom_opponents
            .iter()
            .map(|o| o.car_id.as_str())
            .collect();
        if models.len() == 1 {
            format!("{n} custom · 1 model")
        } else {
            format!("{n} custom · {} models", models.len())
        }
    }

    /// Seeds `custom_opponents` from the current auto grid when opening the editor for the first time.
    pub(crate) fn open_grid_editor(&mut self, cx: &mut Context<Self>) {
        if !self.custom_grid || self.custom_opponents.is_empty() {
            let count = if self.mode == ModeKind::Drag {
                1
            } else {
                self.opponents.max(1)
            };
            if let Some(car) = self.selected_car() {
                let skin_id = car
                    .skins
                    .get(self.skin)
                    .map(|s| s.id.as_str())
                    .unwrap_or("");
                let skins: Vec<String> = car.skins.iter().map(|s| s.id.clone()).collect();
                let mut seeded = race::pick_opponents(&car.id, skin_id, &skins, count);
                for o in &mut seeded {
                    o.ai_level = Some(self.ai_level);
                    o.ai_aggression = Some(self.ai_aggression);
                }
                self.custom_opponents = seeded;
            }
        } else if self.mode == ModeKind::Drag && self.custom_opponents.len() > 1 {
            self.custom_opponents.truncate(1);
        }
        self.custom_grid = !self.custom_opponents.is_empty();
        self.grid_editor_open = true;
        self.grid_editor_focus = 0;
        self.weather_menu = None;
        self.wfx_ctrl_menu = None;
        cx.notify();
    }

    pub(crate) fn close_grid_editor(&mut self, cx: &mut Context<Self>) {
        self.grid_editor_open = false;
        if self.custom_opponents.is_empty() {
            self.custom_grid = false;
        }
        let max_pos = self.effective_opponent_count() + 1;
        self.start_position = self.start_position.clamp(1, max_pos.max(1));
        cx.notify();
    }

    pub(crate) fn reset_grid_to_auto(&mut self, cx: &mut Context<Self>) {
        self.custom_grid = false;
        self.grid_editor_open = false;
        self.start_position = self.start_position.clamp(1, self.opponents + 1);
        cx.notify();
    }

    fn pick_next_skin_for(&self, car: &Car) -> String {
        if car.skins.is_empty() {
            return String::new();
        }
        let player_skin = self
            .selected_car()
            .filter(|c| c.id == car.id)
            .and_then(|c| c.skins.get(self.skin))
            .map(|s| s.id.as_str());
        let used = self
            .custom_opponents
            .iter()
            .filter(|o| o.car_id == car.id)
            .count();
        let pool: Vec<&str> = car
            .skins
            .iter()
            .map(|s| s.id.as_str())
            .filter(|s| Some(*s) != player_skin)
            .collect();
        let pool = if pool.is_empty() {
            car.skins.iter().map(|s| s.id.as_str()).collect()
        } else {
            pool
        };
        pool[used % pool.len()].to_owned()
    }

    pub(crate) fn grid_add_car(&mut self, car_ix: usize, cx: &mut Context<Self>) {
        let Some(car) = self.content.cars.get(car_ix) else {
            return;
        };
        if self.mode != ModeKind::Drag && self.custom_opponents.len() >= MAX_GRID_OPPONENTS {
            return self.set_status("Maximum of 40 AI opponents reached.", true, cx);
        }
        let skin_id = self.pick_next_skin_for(car);
        let slot_idx = if self.mode == ModeKind::Drag {
            0
        } else {
            self.custom_opponents.len()
        };
        let (name, nat) = race::ai_driver_identity(slot_idx);
        let opp = Opponent {
            car_id: car.id.clone(),
            skin_id,
            driver_name: name.to_owned(),
            nationality: nat.to_owned(),
            ai_level: Some(self.ai_level),
            ai_aggression: Some(self.ai_aggression),
            ballast: 0,
            restrictor: 0,
        };
        if self.mode == ModeKind::Drag {
            self.custom_opponents = vec![opp];
            self.grid_editor_focus = 0;
        } else {
            self.custom_opponents.push(opp);
            self.grid_editor_focus = self.custom_opponents.len().saturating_sub(1);
        }
        self.custom_grid = true;
        cx.notify();
    }

    pub(crate) fn grid_replace_car(&mut self, slot: usize, car_ix: usize, cx: &mut Context<Self>) {
        let Some(car) = self.content.cars.get(car_ix) else {
            return;
        };
        let skin_id = self.pick_next_skin_for(car);
        let car_id = car.id.clone();
        if let Some(opp) = self.custom_opponents.get_mut(slot) {
            opp.car_id = car_id;
            opp.skin_id = skin_id;
        }
        self.custom_grid = true;
        cx.notify();
    }

    pub(crate) fn grid_fill_same_class(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.selected_car().cloned() else {
            return;
        };
        let target_count = if self.mode == ModeKind::Drag {
            1
        } else {
            let max_track = self
                .selected_track()
                .and_then(|t| t.layout.pitboxes)
                .map(|p| p.saturating_sub(1) as usize)
                .unwrap_or(15)
                .clamp(1, MAX_GRID_OPPONENTS);
            (self.opponents as usize).max(7).min(max_track)
        };
        let player_class = player
            .class
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let mut pool: Vec<&Car> = match &player_class {
            Some(cls) => self
                .content
                .cars
                .iter()
                .filter(|c| {
                    c.class
                        .as_deref()
                        .map(|x| x.trim().to_lowercase() == *cls)
                        .unwrap_or(false)
                })
                .collect(),
            None => Vec::new(),
        };
        if pool.len() <= 1 {
            // Fall back to same brand, then all installed cars.
            let brand = player.brand_name().to_lowercase();
            let same_brand: Vec<&Car> = self
                .content
                .cars
                .iter()
                .filter(|c| c.brand_name().to_lowercase() == brand)
                .collect();
            if same_brand.len() > 1 {
                pool = same_brand;
            } else if !self.content.cars.is_empty() {
                pool = self.content.cars.iter().collect();
            }
        }
        if pool.is_empty() {
            return;
        }
        // Put non-player cars first so the grid feels genuinely multi-car.
        let mut ordered: Vec<&Car> = pool.iter().copied().filter(|c| c.id != player.id).collect();
        ordered.extend(pool.iter().copied().filter(|c| c.id == player.id));

        let player_skin = player.skins.get(self.skin).map(|s| s.id.as_str());
        let mut per_car_used: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        let mut out = Vec::with_capacity(target_count);
        for i in 0..target_count {
            let car = ordered[i % ordered.len()];
            let seen = per_car_used.entry(car.id.as_str()).or_insert(0);
            let skin_pool: Vec<&str> = car
                .skins
                .iter()
                .map(|s| s.id.as_str())
                .filter(|s| car.id != player.id || Some(*s) != player_skin)
                .collect();
            let skin_id = if !skin_pool.is_empty() {
                skin_pool[*seen % skin_pool.len()].to_owned()
            } else {
                car.skins.first().map(|s| s.id.clone()).unwrap_or_default()
            };
            *seen += 1;
            let (name, nat) = race::ai_driver_identity(i);
            out.push(Opponent {
                car_id: car.id.clone(),
                skin_id,
                driver_name: name.to_owned(),
                nationality: nat.to_owned(),
                ai_level: Some(self.ai_level),
                ai_aggression: Some(self.ai_aggression),
                ballast: 0,
                restrictor: 0,
            });
        }
        self.custom_opponents = out;
        self.custom_grid = true;
        self.grid_editor_focus = 0;
        cx.notify();
    }

    fn grid_duplicate_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.mode == ModeKind::Drag || self.custom_opponents.len() >= MAX_GRID_OPPONENTS {
            return;
        }
        let Some(orig) = self.custom_opponents.get(slot).cloned() else {
            return;
        };
        let skin_id = self
            .content
            .cars
            .iter()
            .find(|c| c.id == orig.car_id)
            .map(|c| self.pick_next_skin_for(c))
            .unwrap_or_else(|| orig.skin_id.clone());
        let (name, nat) = race::ai_driver_identity(self.custom_opponents.len());
        let mut copy = orig;
        copy.skin_id = skin_id;
        copy.driver_name = name.to_owned();
        copy.nationality = nat.to_owned();
        self.custom_opponents.insert(slot + 1, copy);
        self.grid_editor_focus = slot + 1;
        cx.notify();
    }

    fn grid_remove_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        if slot >= self.custom_opponents.len() {
            return;
        }
        self.custom_opponents.remove(slot);
        if self.custom_opponents.is_empty() {
            self.grid_editor_focus = 0;
        } else {
            self.grid_editor_focus = self.grid_editor_focus.min(self.custom_opponents.len() - 1);
        }
        cx.notify();
    }

    fn grid_cycle_skin(&mut self, slot: usize, dir: i32, cx: &mut Context<Self>) {
        let Some(opp) = self.custom_opponents.get(slot) else {
            return;
        };
        let Some(car) = self.content.cars.iter().find(|c| c.id == opp.car_id) else {
            return;
        };
        if car.skins.is_empty() {
            return;
        }
        let at = car
            .skins
            .iter()
            .position(|s| s.id == opp.skin_id)
            .unwrap_or(0) as i32;
        let next = (at + dir).rem_euclid(car.skins.len() as i32) as usize;
        self.custom_opponents[slot].skin_id = car.skins[next].id.clone();
        cx.notify();
    }

    fn grid_step_strength(&mut self, slot: usize, delta: i32, cx: &mut Context<Self>) {
        if let Some(opp) = self.custom_opponents.get_mut(slot) {
            let cur = opp.ai_level.unwrap_or(self.ai_level) as i32;
            opp.ai_level = Some((cur + delta).clamp(50, 100) as u32);
            cx.notify();
        }
    }

    fn grid_step_aggression(&mut self, slot: usize, delta: i32, cx: &mut Context<Self>) {
        if let Some(opp) = self.custom_opponents.get_mut(slot) {
            let cur = opp.ai_aggression.unwrap_or(self.ai_aggression) as i32;
            opp.ai_aggression = Some((cur + delta).clamp(0, 100) as u32);
            cx.notify();
        }
    }

    fn grid_step_ballast(&mut self, slot: usize, delta: i32, cx: &mut Context<Self>) {
        if let Some(opp) = self.custom_opponents.get_mut(slot) {
            let cur = opp.ballast as i32;
            opp.ballast = (cur + delta).clamp(0, 1000) as u32;
            cx.notify();
        }
    }

    fn grid_step_restrictor(&mut self, slot: usize, delta: i32, cx: &mut Context<Self>) {
        if let Some(opp) = self.custom_opponents.get_mut(slot) {
            let cur = opp.restrictor as i32;
            opp.restrictor = (cur + delta).clamp(0, 100) as u32;
            cx.notify();
        }
    }

    fn grid_apply_session_defaults(&mut self, cx: &mut Context<Self>) {
        for opp in &mut self.custom_opponents {
            opp.ai_level = Some(self.ai_level);
            opp.ai_aggression = Some(self.ai_aggression);
        }
        cx.notify();
    }

    pub(crate) fn grid_press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = crate::nav::from_pad(name) else {
            return;
        };
        let len = self.custom_opponents.len();
        match action {
            NavAction::Back => self.close_grid_editor(cx),
            NavAction::Up if len > 0 => {
                self.grid_editor_focus = self.grid_editor_focus.saturating_sub(1);
                self.grid_editor_scroll
                    .scroll_to_item(self.grid_editor_focus);
            }
            NavAction::Down if len > 0 => {
                self.grid_editor_focus = (self.grid_editor_focus + 1).min(len - 1);
                self.grid_editor_scroll
                    .scroll_to_item(self.grid_editor_focus);
            }
            NavAction::Left if len > 0 => self.grid_cycle_skin(self.grid_editor_focus, -1, cx),
            NavAction::Right if len > 0 => self.grid_cycle_skin(self.grid_editor_focus, 1, cx),
            NavAction::Confirm if len > 0 => {
                self.open_picker(PickerKind::GridReplace(self.grid_editor_focus), window);
            }
            NavAction::Secondary => self.open_picker(PickerKind::GridAdd, window),
            _ => {}
        }
    }

    fn mini_stepper(
        id: (&'static str, usize),
        value: String,
        val_w: f32,
        on_dec: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        on_inc: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(theme::border())
            .bg(theme::input_bg())
            .p(px(2.))
            .child(
                div()
                    .id((id.0, id.1 * 2))
                    .role(gpui::Role::Button)
                    .aria_label("Decrease")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icons::icon(icons::MINUS, 11.).text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| on_dec(this, cx))),
            )
            .child(
                div()
                    .w(px(val_w))
                    .text_center()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .whitespace_nowrap()
                    .child(value),
            )
            .child(
                div()
                    .id((id.0, id.1 * 2 + 1))
                    .role(gpui::Role::Button)
                    .aria_label("Increase")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icons::icon(icons::PLUS, 11.).text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| on_inc(this, cx))),
            )
    }

    fn grid_opponent_row(
        &self,
        slot: usize,
        opp: &Opponent,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_drag = self.mode == ModeKind::Drag;
        let car = self.content.cars.iter().find(|c| c.id == opp.car_id);
        let skin = car.and_then(|c| {
            c.skins
                .iter()
                .find(|s| s.id == opp.skin_id)
                .or_else(|| c.skins.first())
        });
        let car_name = car
            .map(|c| c.name.clone())
            .unwrap_or_else(|| opp.car_id.clone());
        let skin_name = skin
            .map(|s| s.name.clone())
            .unwrap_or_else(|| opp.skin_id.clone());
        let skin_count = car.map(|c| c.skins.len()).unwrap_or(0);
        let preview = skin.and_then(|s| s.preview.clone());

        let strength = opp.ai_level.unwrap_or(self.ai_level);
        let aggr = opp.ai_aggression.unwrap_or(self.ai_aggression);
        let driver_label = if opp.driver_name.is_empty() {
            race::ai_driver_identity(slot).0
        } else {
            opp.driver_name.as_str()
        };
        let focused =
            self.input_device.shows_focus() && self.picker.is_none() && self.grid_editor_focus == slot;

        let strength_ctrl = Self::mini_stepper(
            ("g-str", slot),
            format!("{strength}%"),
            42.,
            move |this, cx| this.grid_step_strength(slot, -1, cx),
            move |this, cx| this.grid_step_strength(slot, 1, cx),
            cx,
        );
        let aggr_ctrl = Self::mini_stepper(
            ("g-agg", slot),
            format!("{aggr}%"),
            42.,
            move |this, cx| this.grid_step_aggression(slot, -5, cx),
            move |this, cx| this.grid_step_aggression(slot, 5, cx),
            cx,
        );
        let ballast_ctrl = Self::mini_stepper(
            ("g-bal", slot),
            format!("{} kg", opp.ballast),
            50.,
            move |this, cx| this.grid_step_ballast(slot, -10, cx),
            move |this, cx| this.grid_step_ballast(slot, 10, cx),
            cx,
        );
        let restr_ctrl = Self::mini_stepper(
            ("g-res", slot),
            format!("{}%", opp.restrictor),
            42.,
            move |this, cx| this.grid_step_restrictor(slot, -5, cx),
            move |this, cx| this.grid_step_restrictor(slot, 5, cx),
            cx,
        );

        focus_ring(
            div()
                .id(("grid-row", slot))
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_3()
                .px_3p5()
                .py_2p5()
                .rounded(px(theme::RADIUS_SM))
                .when(divided && !focused, |d| {
                    d.border_b_1().border_color(theme::divider())
                }),
            focused,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.grid_editor_focus = slot;
            cx.notify();
        }))
        .child(
            div()
                .w(px(28.))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::faint())
                .child(format!("#{}", slot + 1)),
        )
        .child(picture(preview, 44.).w(px(78.)))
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
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .truncate()
                                .child(car_name),
                        )
                        .child(
                            div()
                                .id(("g-swap", slot))
                                .role(gpui::Role::Button)
                                .aria_label("Change car")
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_0p5()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(theme::border_strong())
                                .bg(theme::raised())
                                .text_xs()
                                .text_color(theme::muted())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::overlay()).text_color(theme::text()))
                                .child(icons::icon(icons::SWAP, 11.).text_color(theme::muted()))
                                .child("Car")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.grid_editor_focus = slot;
                                    this.open_picker(PickerKind::GridReplace(slot), window);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .when(skin_count > 1, |d| {
                            d.child(
                                div()
                                    .id(("g-skin-prev", slot))
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::raised()))
                                    .child(
                                        icons::icon(icons::CHEVRON_LEFT, 11.)
                                            .text_color(theme::muted()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.grid_cycle_skin(slot, -1, cx);
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::muted())
                                .truncate()
                                .child(format!("{skin_name} · {driver_label}")),
                        )
                        .when(skin_count > 1, |d| {
                            d.child(
                                div()
                                    .id(("g-skin-next", slot))
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::raised()))
                                    .child(
                                        icons::icon(icons::CHEVRON_RIGHT, 11.)
                                            .text_color(theme::muted()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.grid_cycle_skin(slot, 1, cx);
                                    })),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(strength_ctrl)
                .child(aggr_ctrl)
                .child(ballast_ctrl)
                .child(restr_ctrl),
        )
        .when(!is_drag, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        icon_button(("g-dup", slot), icons::COPY, "Duplicate opponent").on_click(
                            cx.listener(move |this, _, _, cx| this.grid_duplicate_slot(slot, cx)),
                        ),
                    )
                    .child(
                        icon_button_tinted(
                            ("g-del", slot),
                            icons::TRASH,
                            "Remove opponent",
                            theme::error(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.grid_remove_slot(slot, cx);
                        })),
                    ),
            )
        })
    }

    pub(crate) fn grid_editor_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.grid_editor_open {
            return None;
        }
        let is_drag = self.mode == ModeKind::Drag;
        let title = if is_drag { "Drag Opponent" } else { "AI Grid" };
        let track = self.selected_track();
        let pitboxes = track.and_then(|t| t.layout.pitboxes);
        let total_cars = self.custom_opponents.len() as u32 + 1;
        let over_pits = pitboxes.is_some_and(|p| total_cars > p);
        let cap_label = match pitboxes {
            Some(p) => format!("{} AI + you / {p} pit boxes", self.custom_opponents.len()),
            None => format!("{} AI + you", self.custom_opponents.len()),
        };
        let track_name = track
            .map(|t| t.layout.name.as_str())
            .unwrap_or("No track selected");
        let dev = self.glyph_device();

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .flex_shrink_0()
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
                            .gap_2p5()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text())
                                    .child(title),
                            )
                            .child(badge(
                                cap_label,
                                if over_pits {
                                    BadgeTone::Warn
                                } else {
                                    BadgeTone::Neutral
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .truncate()
                            .child(format!(
                                "{track_name} · Customize opponent cars, liveries, AI strength, aggression, ballast and restrictor"
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        button_icon(
                            "grid-add-car",
                            icons::PLUS,
                            if is_drag { "Pick car" } else { "Add car" },
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_picker(PickerKind::GridAdd, window);
                            cx.notify();
                        })),
                    )
                    .when(!is_drag, |d| {
                        d.child(
                            button("grid-fill-class", "Fill class").on_click(cx.listener(
                                |this, _, _, cx| this.grid_fill_same_class(cx),
                            )),
                        )
                    })
                    .when(!self.custom_opponents.is_empty(), |d| {
                        d.child(
                            button(
                                "grid-apply-defaults",
                                format!("Sync {}%/{}%", self.ai_level, self.ai_aggression),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.grid_apply_session_defaults(cx);
                            })),
                        )
                    })
                    .child(
                        button("grid-reset-auto", "Auto grid").on_click(cx.listener(
                            |this, _, _, cx| this.reset_grid_to_auto(cx),
                        )),
                    )
                    .child(
                        primary_button_icon("grid-done", icons::CHECK, "Done", None).on_click(
                            cx.listener(|this, _, _, cx| this.close_grid_editor(cx)),
                        ),
                    ),
            );

        let col_hdr = |label: &'static str, w: f32| {
            div()
                .w(px(w))
                .flex_shrink_0()
                .text_center()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::faint())
                .child(label)
        };

        let table_header = div()
            .flex()
            .items_center()
            .gap_3()
            .px_3p5()
            .py_2()
            .border_b_1()
            .border_color(theme::divider())
            .child(
                div()
                    .w(px(28.))
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::faint())
                    .child("#"),
            )
            .child(div().w(px(78.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::faint())
                    .child("CAR & LIVERY"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(col_hdr("STRENGTH", 96.))
                    .child(col_hdr("AGGR.", 96.))
                    .child(col_hdr("BALLAST", 104.))
                    .child(col_hdr("RESTR.", 96.)),
            )
            .when(!is_drag, |d| d.child(div().w(px(76.)).flex_shrink_0()));

        let body: gpui::AnyElement = if self.custom_opponents.is_empty() {
            panel()
                .p_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(icons::icon(icons::USERS, 26.).text_color(theme::faint()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("No opponents on the grid"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Add cars manually, fill from the same class, or switch back to Auto grid."),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            primary_button_icon("grid-empty-add", icons::PLUS, "Add car", None)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_picker(PickerKind::GridAdd, window);
                                    cx.notify();
                                })),
                        )
                        .when(!is_drag, |d| {
                            d.child(button("grid-empty-fill", "Fill class").on_click(
                                cx.listener(|this, _, _, cx| this.grid_fill_same_class(cx)),
                            ))
                        }),
                )
                .into_any_element()
        } else {
            let len = self.custom_opponents.len();
            let mut rows_scroll = div()
                .id("ai-grid-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.grid_editor_scroll);
            for (slot, opp) in self.custom_opponents.iter().enumerate() {
                rows_scroll = rows_scroll.child(self.grid_opponent_row(slot, opp, slot + 1 < len, cx));
            }
            group_card()
                .flex_1()
                .min_h_0()
                .child(table_header.flex_shrink_0())
                .child(rows_scroll)
                .into_any_element()
        };

        let hints = vec![
            hint(&format!("{} ↕", dev.label(NavAction::Up)), "Move"),
            hint(&format!("{} ↔", dev.label(NavAction::Left)), "Skin"),
            hint(dev.label(NavAction::Confirm), "Swap car"),
            hint(dev.label(NavAction::Secondary), "Add car"),
            hint(dev.label(NavAction::Back), "Done"),
        ];

        Some(
            div()
                .id("ai-grid-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .bg(theme::bg())
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .max_w(px(theme::CONTENT_MAX_W + 32.))
                        .mx_auto()
                        .px_4()
                        .py_4()
                        .flex()
                        .flex_col()
                        .gap_3p5()
                        .child(header)
                        .child(body),
                )
                .child(hint_bar(hints, None))
                .into_any_element(),
        )
    }
}
