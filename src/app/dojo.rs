//! Le dojo : fenêtre classique, redimensionnable, avec toutes les fonctions.

use super::{draw_popups, App};
use crate::agent;
use crate::ollama::{Model, Status};
use crate::platform;
use crate::progress::{next_rank, rank_for, XpPath, HONOR_TITLES};
use crate::timers::clock;
use crate::zen_ui::{
    draw_dojo_background_cover, draw_pixel_bar, draw_pixel_plate, draw_tatami_shadow,
    draw_zazen_meditation_halo, install_fonts, zen_button, zen_card, zen_quiz_option_card, BtnKind,
    ZenPalette,
};
use eframe::egui::{
    self, Align, Color32, Frame, Label, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Home,
    Chat,
    Zazen,
    Quiz,
    Actions,
    Settings,
}

impl Tab {
    const ALL: [(Tab, &'static str, &'static str); 6] = [
        (Tab::Home, "Accueil", "accueil"),
        (Tab::Chat, "Discussion", "discussion"),
        (Tab::Zazen, "Respiration", "zazen"),
        (Tab::Quiz, "Énigmes", "enigmes"),
        (Tab::Actions, "Actions", "actions"),
        (Tab::Settings, "Réglages", "reglages"),
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|t| t.2 == name).map(|t| t.0)
    }
}

const CARD: Color32 = Color32::from_rgb(30, 35, 50);

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(21.0).color(ZenPalette::GOLD_LEAF));
    ui.add_space(4.0);
}

fn section(ui: &mut Ui, text: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(text).size(16.0).color(ZenPalette::GOLD_LEAF));
}

fn text(ui: &mut Ui, content: impl Into<String>) {
    let content = RichText::new(content).size(15.0).color(ZenPalette::TEXT_LIGHT);
    ui.add(Label::new(content).wrap());
}

fn hint(ui: &mut Ui, content: impl Into<String>) {
    let content = RichText::new(content).size(13.0).color(ZenPalette::TEXT_DIM);
    ui.add(Label::new(content).wrap());
}

fn bar(ui: &mut Ui, ratio: f32, color: Color32) {
    let size = Vec2::new(ui.available_width(), 10.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    draw_pixel_bar(ui.painter(), rect, ratio, color);
}

fn toggle(ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    let label = RichText::new(label).size(15.0).color(ZenPalette::TEXT_LIGHT);
    ui.checkbox(value, label).changed()
}

impl App {
    pub(super) fn dojo_window(&mut self, ctx: &egui::Context) {
        let builder = ViewportBuilder::default()
            .with_title("Kaze — Dojo")
            // Distinct de la petite fenêtre, pour que les règles du bureau ne s'y appliquent pas.
            .with_app_id("kaze-dojo")
            .with_icon(platform::window_icon())
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([720.0, 480.0]);
        ctx.show_viewport_immediate(ViewportId::from_hash_of("dojo"), builder, |ctx, _| {
            if ctx.input(|i| i.viewport().close_requested()) {
                self.dojo_open = false;
            }
            if std::mem::take(&mut self.dojo_focus) {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| self.dojo_ui(ui));
        });
    }

    pub(super) fn dojo_ui(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        draw_dojo_background_cover(ui.painter(), area, self.background.id());

        let left = Rect::from_min_size(area.min + Vec2::splat(14.0), Vec2::new(176.0, area.height() - 28.0));
        self.dojo_kaze(ui, left);
        let mut nav = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left)
                .layout(Layout::top_down(Align::Min)),
        );
        for (tab, label, _) in Tab::ALL {
            let kind = if self.tab == tab {
                BtnKind::Selected(ZenPalette::GOLD_LEAF)
            } else {
                BtnKind::Secondary
            };
            if zen_button(&mut nav, label, kind, left.width()).clicked() {
                self.tab = tab;
                self.focus_input = true;
            }
        }

        let panel = Rect::from_min_max(Pos2::new(left.max.x + 14.0, left.min.y), area.max - Vec2::splat(14.0));
        let on_paper = self.tab == Tab::Chat;
        let fill = if on_paper {
            ZenPalette::WASHI_BG
        } else {
            Color32::from_rgba_unmultiplied(20, 24, 36, 240)
        };
        draw_pixel_plate(ui.painter(), panel, fill, ZenPalette::SUMI_INK, None);
        let mut content = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(panel.shrink2(Vec2::new(22.0, 18.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        if on_paper {
            self.tab_chat(&mut content);
        } else {
            ScrollArea::vertical()
                .id_salt(self.tab as u8)
                .auto_shrink([false, false])
                .show(&mut content, |ui| {
                    ui.set_max_width(ui.available_width() - 10.0);
                    match self.tab {
                        Tab::Home => self.tab_home(ui),
                        Tab::Zazen => self.tab_zazen(ui),
                        Tab::Quiz => self.tab_quiz(ui),
                        Tab::Actions => self.tab_actions(ui),
                        Tab::Settings => self.tab_settings(ui),
                        Tab::Chat => {}
                    }
                });
        }
        draw_popups(&self.popups, ui.painter(), Pos2::new(left.center().x + 10.0, area.max.y - 190.0));
    }

    fn dojo_kaze(&mut self, ui: &mut Ui, column: Rect) {
        let feet = Pos2::new(column.center().x, column.max.y - 8.0);
        let painter = ui.painter();
        draw_tatami_shadow(painter, feet - Vec2::new(4.0, 4.0), 90.0);
        if let Some(zazen) = &self.zazen {
            let (phase, ratio, _) = zazen.phase();
            let time = self.start.elapsed().as_secs_f32();
            draw_zazen_meditation_halo(painter, feet - Vec2::new(0.0, 70.0), time, phase, ratio);
        }
        let rect = Rect::from_center_size(feet - Vec2::new(0.0, 62.0), Vec2::new(180.0, 130.5));
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let texture = self.animator.current_texture().id();
        painter.image(texture, rect, full, Color32::WHITE);
    }

    fn tab_home(&mut self, ui: &mut Ui) {
        let level = self.progress.global_level();
        title(ui, self.progress.display_title());
        text(ui, rank_for(level.level).1);
        ui.add_space(6.0);
        bar(ui, level.ratio(), ZenPalette::GOLD_LEAF);
        let next = next_rank(level.level)
            .map(|(lvl, name)| format!("   Prochain rang au niveau {lvl} : {name}"))
            .unwrap_or_default();
        hint(ui, format!("Niveau {} : {} / {} XP{next}", level.level, level.into, level.need));

        section(ui, "Aujourd'hui");
        let goals = [
            ("3 respirations", self.progress.daily_breaths, 3, Tab::Zazen, XpPath::Zazen),
            ("1 énigme", self.progress.daily_quizzes, 1, Tab::Quiz, XpPath::Eveil),
            ("1 action", self.progress.daily_actions, 1, Tab::Actions, XpPath::Bushido),
        ];
        ui.horizontal_wrapped(|ui| {
            for (label, done, goal, tab, path) in goals {
                let (label, kind) = if done >= goal {
                    (format!("{label} : fait"), BtnKind::Success)
                } else {
                    (format!("{label} ({done}/{goal})"), BtnKind::Selected(path.color()))
                };
                if zen_button(ui, &label, kind, 150.0).clicked() {
                    self.tab = tab;
                }
            }
        });
        if self.progress.next_step().is_none() {
            hint(ui, "Harmonie du jour accomplie. Bravo !");
        }
        if self.progress.visit_streak > 1 {
            hint(ui, format!("{} jours de suite.", self.progress.visit_streak));
        }

        section(ui, "Les trois voies");
        for path in [XpPath::Zazen, XpPath::Eveil, XpPath::Bushido] {
            let lvl = self.progress.path_level(path);
            let card = zen_card(ui, CARD, CARD, Some(path.color()), 14, 8, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(path.label()).size(16.0).color(path.color()));
                    hint(ui, format!("niveau {}, {}", lvl.level, path.mastery_title(lvl.level)));
                });
                bar(ui, lvl.ratio(), path.color());
            });
            card.response
                .on_hover_text(format!("{}\n{}", path.subtitle(), path.how_to()));
        }

        section(ui, "Titres");
        hint(ui, "Clique sur un titre débloqué pour le porter. Survole les autres pour savoir comment les obtenir.");
        ui.horizontal_wrapped(|ui| {
            for t in HONOR_TITLES {
                let unlocked = self.progress.is_title_unlocked(t.id);
                let worn = self.progress.equipped_title_id.as_deref() == Some(t.id);
                let kind = if worn {
                    BtnKind::Selected(t.category.color())
                } else if unlocked {
                    BtnKind::Paper
                } else {
                    BtnKind::Secondary
                };
                let name = if unlocked { t.name.to_string() } else { format!("({})", t.name) };
                let resp = zen_button(ui, &name, kind, 0.0).on_hover_text(t.condition_desc);
                if resp.clicked() && unlocked {
                    self.progress.equipped_title_id = (!worn).then(|| t.id.to_string());
                    self.progress.save();
                }
            }
        });
    }

    fn tab_chat(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let model = self.model().unwrap_or_else(|| "Ollama n'est pas prêt".into());
            let label = RichText::new(model).size(13.0).color(ZenPalette::SUMI_MUTED);
            ui.label(label);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.entries.is_empty() {
                    return;
                }
                if zen_button(ui, "Effacer", BtnKind::Paper, 0.0).clicked() {
                    self.clear_chat();
                }
                if zen_button(ui, "Exporter", BtnKind::Paper, 0.0).clicked() {
                    self.export("");
                }
            });
        });
        ui.add_space(6.0);
        self.chat_ui(ui, "dojo");
    }

    fn tab_zazen(&mut self, ui: &mut Ui) {
        title(ui, "Respiration guidée");
        match &self.zazen {
            Some(zazen) => {
                let (phase, ratio, breaths) = zazen.phase();
                let elapsed = clock(zazen.started.elapsed().as_secs());
                ui.add_space(20.0);
                ui.label(RichText::new(phase.label()).size(40.0).color(phase.color()));
                ui.add_space(8.0);
                bar(ui, ratio, phase.color());
                text(ui, format!("{elapsed}, souffles : {breaths}"));
                ui.add_space(10.0);
                if zen_button(ui, "Terminer", BtnKind::Danger, 140.0).clicked() {
                    self.stop_zazen();
                }
            }
            None => {
                text(ui, "Inspire 4 secondes, retiens 3 secondes, expire 5 secondes. Suis le cercle autour de Kaze.");
                ui.add_space(8.0);
                if zen_button(ui, "Commencer", BtnKind::Primary, 140.0).clicked() {
                    self.start_zazen();
                }
            }
        }
        section(ui, "Ton parcours");
        text(
            ui,
            format!(
                "{} minutes en {} séances, {} souffles. Plus longue séance : {}.",
                self.progress.meditation_secs / 60,
                self.progress.meditation_sessions,
                self.progress.total_breaths,
                clock(self.progress.best_session_secs),
            ),
        );
    }

    fn tab_quiz(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        title(ui, "Énigmes");
        ui.horizontal_wrapped(|ui| {
            for topic in ["Culture générale", "Sciences", "Histoire", "Japon", "Informatique", "Nature", "Cinéma"] {
                let kind = if self.quiz.topic == topic {
                    BtnKind::Selected(ZenPalette::GOLD_LEAF)
                } else {
                    BtnKind::Secondary
                };
                if zen_button(ui, topic, kind, 0.0).clicked() {
                    self.quiz.topic = topic.into();
                }
            }
        });
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.quiz.topic)
                .hint_text("Ou ton propre sujet")
                .font(egui::FontId::proportional(15.0))
                .text_color(ZenPalette::SUMI_INK)
                .margin(Margin::symmetric(8, 5))
                .desired_width(280.0);
            let resp = ui.add(edit);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let label = if self.quiz.current.is_some() { "Suivante" } else { "Commencer" };
            let clicked = !self.quiz.loading && zen_button(ui, label, BtnKind::Primary, 110.0).clicked();
            if (enter || clicked) && !self.quiz.loading {
                self.ask_quiz(&ctx);
            }
            if self.quiz.streak > 1 {
                hint(ui, format!("Série de {}", self.quiz.streak));
            }
        });
        ui.add_space(8.0);

        if self.quiz.loading {
            text(ui, "Kaze prépare une question…");
        }
        if let Some(error) = &self.quiz.error {
            ui.label(RichText::new(error).size(15.0).color(ZenPalette::SAKURA));
        }
        let Some(quiz) = self.quiz.current.clone() else {
            return;
        };
        zen_card(ui, ZenPalette::WASHI_BG, ZenPalette::SUMI_INK, None, 14, 12, |ui| {
            let question = RichText::new(&quiz.question).size(17.0).color(ZenPalette::SUMI_INK);
            ui.add(Label::new(question).wrap());
        });
        ui.add_space(4.0);
        let width = ui.available_width();
        let mut choice = None;
        for (i, option) in quiz.options.iter().enumerate() {
            let kind = match self.quiz.chosen {
                None => BtnKind::Paper,
                Some(_) if i == quiz.correct_idx => BtnKind::Success,
                Some(c) if i == c => BtnKind::Danger,
                Some(_) => BtnKind::Secondary,
            };
            // Hauteur selon la longueur, pour ne jamais couper une réponse.
            let lines = (option.chars().count() as f32 * 8.0 / (width - 60.0)).ceil().max(1.0);
            let size = Vec2::new(width, 24.0 + lines * 18.0);
            let letter = ["A", "B", "C", "D"][i];
            if zen_quiz_option_card(ui, letter, option, kind, size).clicked() {
                choice = Some(i);
            }
        }
        if let Some(i) = choice {
            self.answer_quiz(i);
        }
        if let Some(chosen) = self.quiz.chosen {
            let (verdict, color) = if chosen == quiz.correct_idx {
                ("Bonne réponse !", ZenPalette::JADE_LIGHT)
            } else {
                ("Pas tout à fait.", ZenPalette::SAKURA)
            };
            ui.add_space(4.0);
            ui.label(RichText::new(verdict).size(17.0).color(color));
            text(ui, &quiz.explanation);
            hint(ui, "Question écrite par une IA locale : elle peut se tromper.");
        }
    }

    fn tab_actions(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        title(ui, "Actions");

        if !self.timers.active.is_empty() {
            let mut cancel = None;
            for t in &self.timers.active {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(clock(t.remaining())).size(18.0).color(ZenPalette::JADE_LIGHT));
                    text(ui, &t.label);
                    if zen_button(ui, "Annuler", BtnKind::Secondary, 0.0).clicked() {
                        cancel = Some(t.id);
                    }
                });
                bar(ui, t.ratio(), ZenPalette::JADE_LIGHT);
            }
            if let Some(id) = cancel {
                self.timers.cancel(&id.to_string());
            }
        }

        type Group = (&'static str, &'static [(&'static str, &'static str, &'static str)]);
        const GROUPS: &[Group] = &[
            ("Temps", &[
                ("Concentration 25 min", "start_pomodoro", "25"),
                ("Concentration 50 min", "start_pomodoro", "50"),
                ("Thé 3 min", "start_timer", "3 min Thé"),
                ("Pause 5 min", "start_timer", "5 min Pause"),
                ("Pâtes 10 min", "start_timer", "10 min Pâtes"),
            ]),
            ("Ordinateur", &[
                ("État général", "system_status", "overview"),
                ("Applications gourmandes", "system_status", "processes"),
                ("Réseau", "system_status", "network"),
                ("Batterie", "system_status", "battery"),
                ("Capture d'écran", "screenshot", ""),
                ("Verrouiller", "lock_screen", ""),
            ]),
            ("Son et musique", &[
                ("Volume -", "set_volume", "-10"),
                ("Volume +", "set_volume", "+10"),
                ("Muet", "set_volume", "mute"),
                ("Lecture / pause", "media", "toggle"),
                ("Précédent", "media", "previous"),
                ("Suivant", "media", "next"),
            ]),
            ("Ouvrir", &[
                ("Fichiers", "open_app", "fichiers"),
                ("Navigateur", "open_app", "navigateur"),
                ("Terminal", "open_app", "terminal"),
                ("Calculatrice", "open_app", "calculatrice"),
                ("Mes notes", "read_notes", ""),
            ]),
        ];
        for (name, items) in GROUPS {
            section(ui, name);
            ui.horizontal_wrapped(|ui| {
                for (label, action, arg) in *items {
                    if zen_button(ui, label, BtnKind::Secondary, 120.0).clicked() {
                        self.direct(&ctx, action, arg);
                    }
                }
            });
        }
        if let Some(last) = self.entries.iter().rev().find(|e| e.role == agent::Role::Action) {
            section(ui, "Dernier résultat");
            zen_card(ui, CARD, CARD, None, 14, 10, |ui| {
                if let Some(task) = &last.task {
                    hint(ui, task.describe());
                }
                let short: Vec<&str> = last.text.lines().take(12).collect();
                text(ui, short.join("\n"));
            });
        }
    }

    fn tab_settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        title(ui, "Réglages");

        section(ui, "Modèle");
        match self.status.clone() {
            Status::Ready(models) => {
                let current = self.model().unwrap_or_default();
                let label = |m: &Model| format!("{}  ({:.1} Go)", m.name, m.size as f64 / 1e9);
                egui::ComboBox::from_id_salt("modele")
                    .selected_text(RichText::new(&current).size(15.0))
                    .width(ui.available_width().min(460.0))
                    .show_ui(ui, |ui| {
                        for m in &models {
                            if ui.selectable_label(m.name == current, label(m)).clicked() {
                                self.cfg.model = Some(m.name.clone());
                                self.cfg.save();
                            }
                        }
                    });
                hint(ui, "Un petit modèle répond vite, un gros répond mieux. Pour que Kaze puisse agir, choisis-en un qui gère les outils (qwen, llama3.1…).");
            }
            _ => {
                text(ui, "Ollama n'est pas prêt.");
                if zen_button(ui, "Configurer", BtnKind::Primary, 0.0).clicked() {
                    self.tab = Tab::Chat;
                }
            }
        }

        section(ui, "Apparence");
        ui.horizontal_wrapped(|ui| {
            text(ui, "Taille");
            for (label, scale) in [("Petit", 0.85), ("Normal", 1.0), ("Grand", 1.2), ("Très grand", 1.45)] {
                let selected = (self.cfg.scale - scale).abs() < 0.01;
                let kind = if selected {
                    BtnKind::Selected(ZenPalette::GOLD_LEAF)
                } else {
                    BtnKind::Secondary
                };
                if zen_button(ui, label, kind, 0.0).clicked() && !selected {
                    self.set_scale(&ctx, scale);
                }
            }
        });
        let mut pixel = !self.cfg.readable_font;
        if toggle(ui, &mut pixel, "Police pixel (plus jolie, moins lisible)") {
            self.cfg.readable_font = !pixel;
            install_fonts(&ctx, self.cfg.readable_font);
            self.cfg.save();
        }
        if toggle(ui, &mut self.cfg.always_on_top, "Garder Kaze au premier plan") {
            self.set_always_on_top(&ctx);
        }
        let mut roaming = self.cfg.roaming;
        if toggle(ui, &mut roaming, "Laisser Kaze se balader sur le bureau") {
            self.toggle_roaming();
        }
        let mut autostart = self.autostart;
        if toggle(ui, &mut autostart, "Lancer Kaze à l'ouverture de la session") {
            match platform::set_autostart(autostart) {
                Ok(()) => self.autostart = autostart,
                Err(e) => self.notice(format!("Impossible : {e}")),
            }
        }

        section(ui, "Ce que Kaze peut faire sans demander");
        let p = &mut self.progress.permissions;
        let mut changed = toggle(ui, &mut p.auto_allow_system_info, "Lire l'état de l'ordinateur");
        changed |= toggle(ui, &mut p.auto_allow_media_audio, "Son, musique et captures d'écran");
        changed |= toggle(ui, &mut p.auto_allow_read_files, "Lire mes fichiers et mon presse-papiers");
        changed |= toggle(ui, &mut p.auto_allow_apps_url, "Ouvrir des applications et des sites");
        hint(ui, "Les commandes de terminal demandent toujours ton accord.");
        changed |= toggle(
            ui,
            &mut self.progress.sensei_autonomy,
            "Me donner un conseil de temps en temps",
        );
        if changed {
            self.progress.save();
        }

        section(ui, "Ce que Kaze sait de toi");
        let mut remove = None;
        for (i, fact) in self.memory.facts.iter().enumerate() {
            ui.horizontal(|ui| {
                if zen_button(ui, "Oublier", BtnKind::Secondary, 0.0).clicked() {
                    remove = Some(i);
                }
                text(ui, fact);
            });
        }
        if let Some(i) = remove {
            self.memory.remove(i);
        }
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.memory_input)
                .hint_text("Ex. : je m'appelle Léa, j'apprends le Rust")
                .font(egui::FontId::proportional(15.0))
                .text_color(ZenPalette::SUMI_INK)
                .margin(Margin::symmetric(8, 5))
                .desired_width(340.0);
            let resp = ui.add(edit);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if zen_button(ui, "Retenir", BtnKind::Primary, 0.0).clicked() || enter {
                let fact = std::mem::take(&mut self.memory_input);
                self.memory.remember(&fact);
            }
        });

        section(ui, "Personnalité et données");
        ui.horizontal_wrapped(|ui| {
            if zen_button(ui, "Modifier la personnalité", BtnKind::Secondary, 0.0).clicked() {
                let _ = platform::open_path(&agent::role_file().to_string_lossy());
            }
            if zen_button(ui, "Ouvrir le dossier de données", BtnKind::Secondary, 0.0).clicked() {
                let _ = platform::open_path(&platform::data_dir().to_string_lossy());
            }
            if zen_button(ui, "Quitter Kaze", BtnKind::Danger, 0.0).clicked() {
                self.quit(&ctx);
            }
        });
        if let Some((notice, _)) = &self.notice {
            hint(ui, notice.clone());
        }
        hint(ui, format!("Version {}. Aucune donnée ne quitte ton ordinateur.", env!("CARGO_PKG_VERSION")));
    }
}
