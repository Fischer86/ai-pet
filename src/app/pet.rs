//! La petite fenêtre transparente : Kaze, son menu et sa bulle.
//!
//! La fenêtre épouse toujours ce qu'elle montre. Une grande fenêtre invisible au premier
//! plan intercepterait les clics destinés au bureau.

use super::{draw_popups, App, Tab, View};
use crate::sprites::PetMood;
use crate::timers::clock;
use crate::zen_ui::{
    draw_outlined_text, draw_pixel_bar, draw_pixel_floating_island, draw_pixel_plate,
    draw_washi_speech_bubble, draw_zazen_meditation_halo, zen_button, BtnKind, ZenPalette,
};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Key, Layout, Pos2, Rect, Sense, Vec2, ViewportCommand,
};
use std::time::{Duration, Instant};

pub const IDLE_SIZE: Vec2 = Vec2::new(250.0, 180.0);
const ZAZEN_SIZE: Vec2 = Vec2::new(250.0, 310.0);
const MENU_SIZE: Vec2 = Vec2::new(280.0, 560.0);
const CHAT_SIZE: Vec2 = Vec2::new(440.0, 600.0);
/// Hauteur occupée par Kaze sous la bulle.
const PET_HEIGHT: f32 = 168.0;

/// Position et taille de la fenêtre. Le point fixe est le milieu du bas : Kaze ne bouge
/// pas quand sa bulle s'ouvre au-dessus de lui.
pub struct Window {
    anchor: Option<Pos2>,
    size: Vec2,
    expected: Pos2,
    settle_until: Instant,
    checked: bool,
}

impl Window {
    pub fn new(anchor: Option<[f32; 2]>) -> Self {
        Self {
            anchor: anchor.map(Pos2::from),
            size: Vec2::ZERO,
            expected: Pos2::ZERO,
            settle_until: Instant::now(),
            checked: false,
        }
    }

    pub fn anchor(&self) -> Option<[f32; 2]> {
        self.anchor.map(Into::into)
    }

    pub fn rescale(&mut self, factor: f32) {
        self.anchor = self.anchor.map(|a| (a.to_vec2() * factor).to_pos2());
        self.size = Vec2::ZERO;
    }

    fn sync(&mut self, ctx: &egui::Context, wanted: Vec2) {
        let (monitor, outer) =
            ctx.input(|i| (i.viewport().monitor_size, i.viewport().outer_rect));
        let monitor = monitor.filter(|m| m.x > 300.0 && m.y > 300.0);

        if !self.checked {
            if let Some(m) = monitor {
                self.checked = true;
                // Premier lancement, ou écran débranché depuis : retour en bas à droite.
                let visible = |a: Pos2| {
                    (20.0..m.x).contains(&a.x) && (80.0..m.y + 40.0).contains(&a.y)
                };
                if !self.anchor.is_some_and(visible) {
                    self.anchor = Some(Pos2::new(m.x - 170.0, m.y - 70.0));
                }
                self.size = Vec2::ZERO;
            }
        }
        if self.size != wanted {
            self.size = wanted;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted));
            self.place(ctx, monitor);
        } else if Instant::now() >= self.settle_until {
            // La fenêtre n'est pas où on l'a mise : l'utilisateur l'a déplacée.
            if let Some(outer) = outer.filter(|o| (o.min - self.expected).length() > 3.0) {
                self.expected = outer.min;
                self.anchor = Some(outer.min + Vec2::new(wanted.x / 2.0, wanted.y));
            }
        }
    }

    fn place(&mut self, ctx: &egui::Context, monitor: Option<Vec2>) {
        let Some(anchor) = self.anchor else {
            return;
        };
        let mut pos = anchor - Vec2::new(self.size.x / 2.0, self.size.y);
        // Garde la bulle à l'écran. On ne connaît que la taille de l'écran, pas sa place :
        // sur un écran secondaire, on ne touche à rien.
        if let Some(m) = monitor.filter(|m| (0.0..=m.x).contains(&anchor.x)) {
            pos.x = pos.x.min(m.x - self.size.x).max(0.0);
            if (0.0..=m.y + 40.0).contains(&anchor.y) {
                pos.y = pos.y.max(0.0);
            }
        }
        self.expected = pos;
        self.settle_until = Instant::now() + Duration::from_millis(500);
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
    }
}

/// Balade : petits trajets entrecoupés de pauses.
pub struct Roam {
    velocity: f32,
    next: Instant,
}

impl Default for Roam {
    fn default() -> Self {
        Self {
            velocity: 0.0,
            next: Instant::now() + Duration::from_secs(3),
        }
    }
}

impl Roam {
    pub fn moving(&self) -> bool {
        self.velocity != 0.0
    }

    fn pause(&mut self, secs: u64) {
        self.velocity = 0.0;
        self.next = Instant::now() + Duration::from_secs(secs);
    }
}

impl App {
    fn wanted_size(&self) -> Vec2 {
        match self.view {
            View::Chat => CHAT_SIZE,
            View::Menu => MENU_SIZE,
            View::Idle if self.zazen.is_some() => ZAZEN_SIZE,
            View::Idle => IDLE_SIZE,
        }
    }

    pub(super) fn pet_window(&mut self, ctx: &egui::Context) {
        self.roam(ctx);
        self.window.sync(ctx, self.wanted_size());
        if self.window.anchor() != self.cfg.anchor && !self.roam.moving() {
            let released = !ctx.input(|i| i.pointer.any_down());
            if released && Instant::now() >= self.window.settle_until {
                self.save_anchor();
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.view != View::Idle {
                self.view = View::Idle;
            } else if self.zazen.is_some() {
                self.stop_zazen();
            }
        }

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                let area = ui.max_rect();
                // Juste après un changement de vue, la fenêtre n'a pas encore sa nouvelle taille.
                let ready = area.height() >= self.wanted_size().y - 20.0;
                self.draw_pet(ui, area);
                if !ready {
                    ctx.request_repaint();
                } else {
                    match self.view {
                        View::Chat => self.chat_bubble(ui, area),
                        View::Menu => self.menu(ui, area),
                        View::Idle if self.zazen.is_some() => self.zazen_plate(ui, area),
                        View::Idle => {}
                    }
                }
                let base = Pos2::new(area.center().x, area.max.y - 110.0);
                draw_popups(&self.popups, ui.painter(), base);
            });
    }

    fn roam(&mut self, ctx: &egui::Context) {
        let free = self.cfg.roaming
            && self.view == View::Idle
            && self.zazen.is_none()
            && !self.busy()
            && !ctx.input(|i| i.pointer.any_down());
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        let (true, Some(monitor), Some(anchor)) = (free, monitor, self.window.anchor) else {
            self.roam.velocity = 0.0;
            return;
        };
        if Instant::now() >= self.roam.next {
            let noise = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_micros());
            if self.roam.moving() {
                self.roam.pause(6 + (noise % 14) as u64);
                self.mood(PetMood::Idle, 1);
            } else {
                self.roam.velocity = if noise & 1 == 0 { 1.5 } else { -1.5 };
                self.roam.next = Instant::now() + Duration::from_secs(3 + (noise / 7 % 5) as u64);
                self.animator.set_mood(PetMood::Run, None);
            }
        }
        if self.roam.moving() {
            let (min, max) = (IDLE_SIZE.x / 2.0, monitor.x - IDLE_SIZE.x / 2.0);
            let x = anchor.x + self.roam.velocity;
            if x < min {
                self.roam.velocity = 1.5;
            } else if x > max {
                self.roam.velocity = -1.5;
            }
            self.animator.facing_left = self.roam.velocity < 0.0;
            self.window.anchor = Some(Pos2::new(x, anchor.y));
            self.window.place(ctx, Some(monitor));
        }
    }

    fn draw_pet(&mut self, ui: &mut egui::Ui, area: Rect) {
        let time = self.start.elapsed().as_secs_f32();
        let cx = area.center().x;
        let bottom = area.max.y;
        let bob = (time * 2.0).sin() * 2.2;
        let island = Pos2::new(cx, bottom - 72.0 + bob);
        let level = self.progress.global_level();

        let body = Rect::from_min_max(
            Pos2::new(cx - 80.0, bottom - PET_HEIGHT + 6.0),
            Pos2::new(cx + 80.0, bottom - 40.0),
        );
        let resp = ui
            .interact(body, ui.id().with("kaze"), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::PointingHand);

        let painter = ui.painter();
        let mut accent = ZenPalette::mood_accent(self.animator.current_mood);
        if let Some(zazen) = &self.zazen {
            let (phase, ratio, _) = zazen.phase();
            accent = phase.color();
            draw_zazen_meditation_halo(painter, island - Vec2::new(0.0, 36.0), time, phase, ratio);
        } else {
            self.particles
                .update_and_draw(painter, island - Vec2::new(0.0, 36.0), 62.0, time);
        }
        draw_pixel_floating_island(painter, island, time, accent, level.level);
        let sprite = Rect::from_center_size(island + Vec2::new(6.0, -42.0), Vec2::new(120.0, 87.0));
        let texture = self.animator.current_texture().id();
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(texture, sprite, full, Color32::WHITE);

        if self.unread && self.view == View::Idle {
            let pos = island + Vec2::new(58.0, -84.0);
            draw_outlined_text(painter, pos, Align2::CENTER_CENTER, "!", 28.0, ZenPalette::GOLD_LEAF);
        }

        if resp.drag_started() {
            self.roam.pause(20);
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        } else if resp.secondary_clicked() {
            self.view = if self.view == View::Menu { View::Idle } else { View::Menu };
        } else if resp.clicked() {
            self.view = if self.view == View::Idle { View::Chat } else { View::Idle };
            self.focus_input = true;
            self.mood(PetMood::Attack, 1);
            if self.last_pat.is_none_or(|t| t.elapsed().as_secs() > 3600) {
                self.last_pat = Some(Instant::now());
                self.grant_xp(crate::progress::XpPath::Bushido, 1, "Salut");
            }
        }
        if self.view == View::Chat {
            self.unread = false;
        }
        self.name_plate(ui, Pos2::new(cx, bottom - 20.0));
    }

    /// Plaque sous l'îlot : prochain minuteur s'il y en a un, sinon niveau.
    fn name_plate(&mut self, ui: &mut egui::Ui, center: Pos2) {
        let rect = Rect::from_center_size(center, Vec2::new(212.0, 36.0));
        let resp = ui
            .interact(rect, ui.id().with("plate"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let painter = ui.painter();
        let border = if resp.hovered() { ZenPalette::GOLD_LEAF } else { ZenPalette::SUMI_INK };
        draw_pixel_plate(painter, rect, ZenPalette::INDIGO_PILL, border, None);

        let level = self.progress.global_level();
        let (left, right, ratio, color) = match self.timers.active.first() {
            Some(t) => (
                t.label.clone(),
                clock(t.remaining()),
                t.ratio(),
                ZenPalette::JADE_LIGHT,
            ),
            None => (
                self.progress.short_display_title().to_string(),
                format!("Nv.{}", level.level),
                level.ratio(),
                ZenPalette::GOLD_LEAF,
            ),
        };
        let left: String = if left.chars().count() > 18 {
            left.chars().take(17).chain(['…']).collect()
        } else {
            left
        };
        let y = rect.min.y + 13.0;
        draw_outlined_text(painter, Pos2::new(rect.min.x + 12.0, y), Align2::LEFT_CENTER, &left, 13.0, color);
        draw_outlined_text(painter, Pos2::new(rect.max.x - 12.0, y), Align2::RIGHT_CENTER, &right, 13.0, ZenPalette::TEXT_LIGHT);
        let bar = Rect::from_min_size(rect.min + Vec2::new(12.0, 23.0), Vec2::new(rect.width() - 24.0, 7.0));
        draw_pixel_bar(painter, bar, ratio, color);
        if resp.clicked() {
            self.open_dojo(Tab::Home);
        }
    }

    fn bubble(&self, ui: &mut egui::Ui, area: Rect) -> egui::Ui {
        let rect = Rect::from_min_max(
            area.min + Vec2::splat(4.0),
            Pos2::new(area.max.x - 4.0, area.max.y - PET_HEIGHT + 8.0),
        );
        let accent = ZenPalette::mood_accent(self.animator.current_mood);
        draw_washi_speech_bubble(ui.painter(), rect, accent, 1.0);
        let inner = Rect::from_min_max(
            rect.min + Vec2::new(16.0, 11.0),
            rect.max - Vec2::new(16.0, 28.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(inner.expand(3.0));
        child
    }

    fn chat_bubble(&mut self, ui: &mut egui::Ui, area: Rect) {
        let mut ui = self.bubble(ui, area);
        ui.horizontal(|ui| {
            // Place du sceau rouge dessiné dans le coin de la bulle.
            ui.add_space(16.0);
            ui.label(egui::RichText::new("Kaze").size(16.0).color(ZenPalette::VERMILION));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if zen_button(ui, "Fermer", BtnKind::Paper, 0.0).clicked() {
                    self.view = View::Idle;
                }
                if zen_button(ui, "Agrandir", BtnKind::Paper, 0.0).clicked() {
                    self.open_dojo(Tab::Chat);
                }
                if !self.entries.is_empty() && zen_button(ui, "Effacer", BtnKind::Paper, 0.0).clicked() {
                    self.clear_chat();
                }
            });
        });
        ui.add_space(4.0);
        self.chat_ui(&mut ui, "bulle");
    }

    fn menu(&mut self, ui: &mut egui::Ui, area: Rect) {
        let mut ui = self.bubble(ui, area);
        let ctx = ui.ctx().clone();
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.y = 5.0;
        let width = ui.available_width();
        let mut chosen = None;
        let roam = if self.cfg.roaming { "Arrêter la balade" } else { "Partir en balade" };
        let items = [
            ("Parler", "chat"),
            ("Concentration 25 min", "focus"),
            ("Minuteur 5 min", "timer"),
            ("Respirer", "zazen"),
            ("Énigme", "quiz"),
            ("Actions", "actions"),
            ("Dojo", "dojo"),
            (roam, "roam"),
            ("Réglages", "settings"),
            ("Quitter", "quit"),
        ];
        for (label, id) in items {
            let kind = match id {
                "chat" => BtnKind::Primary,
                _ => BtnKind::Paper,
            };
            if zen_button(&mut ui, label, kind, width).clicked() {
                chosen = Some(id);
            }
        }
        let Some(id) = chosen else {
            return;
        };
        self.view = View::Idle;
        match id {
            "chat" => {
                self.view = View::Chat;
                self.focus_input = true;
            }
            "focus" => self.direct(&ctx, "start_pomodoro", "25"),
            "timer" => self.direct(&ctx, "start_timer", "5 min"),
            "zazen" => self.start_zazen(),
            "quiz" => self.open_dojo(Tab::Quiz),
            "actions" => self.open_dojo(Tab::Actions),
            "dojo" => self.open_dojo(Tab::Home),
            "roam" => self.toggle_roaming(),
            "settings" => self.open_dojo(Tab::Settings),
            _ => self.quit(&ctx),
        }
    }

    fn zazen_plate(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some(zazen) = &self.zazen else {
            return;
        };
        let (phase, ratio, breaths) = zazen.phase();
        let elapsed = clock(zazen.started.elapsed().as_secs());
        let rect = Rect::from_min_size(area.min + Vec2::splat(6.0), Vec2::new(area.width() - 12.0, 100.0));
        draw_pixel_plate(ui.painter(), rect, ZenPalette::INDIGO_CARD, phase.color(), None);
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(16.0, 12.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        ui.label(egui::RichText::new(phase.label()).size(20.0).color(phase.color()));
        let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
        draw_pixel_bar(ui.painter(), bar, ratio, phase.color());
        let mut stop = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{elapsed}  Souffles : {breaths}"))
                    .size(13.0)
                    .color(ZenPalette::TEXT_LIGHT),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                stop = zen_button(ui, "Terminer", BtnKind::Paper, 0.0).clicked();
            });
        });
        if stop {
            self.stop_zazen();
        }
    }
}
