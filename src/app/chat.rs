//! La conversation, partagée par la bulle de Kaze et l'onglet Discussion du dojo.

use super::{Activity, App};
use crate::agent::{Entry, Role};
use crate::ollama::{self, Status};
use crate::platform;
use crate::tasks::Task;
use crate::zen_ui::{draw_pixel_bar, zen_button, BtnKind, ZenPalette};
use eframe::egui::{
    self, Align, Color32, Frame, Key, Label, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    Ui, Vec2,
};
use std::sync::atomic::Ordering;

/// Commandes affichées pendant la frappe : nom, argument, description.
pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("/timer", "5m Thé", "minuteur"),
    ("/pomo", "25", "session de concentration"),
    ("/timers", "", "minuteurs en cours"),
    ("/cancel", "[nom]", "annuler un minuteur, ou tous"),
    ("/note", "texte", "enregistrer une note"),
    ("/notes", "", "lire les notes"),
    ("/retiens", "fait", "me faire retenir quelque chose"),
    ("/sys", "", "état de l'ordinateur"),
    ("/top", "", "applications gourmandes"),
    ("/net", "", "réseau"),
    ("/bat", "", "batterie"),
    ("/vol", "+10", "volume (+10, -10, 50, mute)"),
    ("/media", "next", "musique (play, pause, next, prev)"),
    ("/shot", "", "capture d'écran"),
    ("/lock", "", "verrouiller la session"),
    ("/open", "firefox", "ouvrir une application"),
    ("/web", "recherche", "ouvrir un site ou chercher"),
    ("/ls", "~/Documents", "lister un dossier"),
    ("/find", "nom", "chercher un fichier"),
    ("/clip", "", "lire le presse-papiers"),
    ("/zazen", "", "respiration guidée"),
    ("/eveil", "[sujet]", "une énigme"),
    ("/conseil", "", "un conseil de Kaze"),
    ("/balade", "", "marcher sur le bureau"),
    ("/dojo", "", "ouvrir le dojo"),
    ("/model", "nom", "changer de modèle"),
    ("/copy", "", "copier la dernière réponse"),
    ("/export", "[nom]", "enregistrer la conversation"),
    ("/clear", "", "effacer la conversation"),
    ("/reglages", "", "réglages"),
    ("/quit", "", "quitter"),
];

const SUGGESTIONS: [&str; 4] = [
    "Comment va mon ordinateur ?",
    "Mets un minuteur de 5 min pour le thé",
    "Explique-moi une idée en deux phrases",
    "Aide-moi à organiser ma journée",
];

fn card(fill: Color32, border: Color32) -> Frame {
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(Margin::symmetric(10, 7))
}

fn ink(text: impl Into<String>) -> RichText {
    RichText::new(text).size(15.0).color(ZenPalette::SUMI_INK)
}

fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(ZenPalette::SUMI_MUTED)
}

impl App {
    pub(super) fn chat_ui(&mut self, ui: &mut Ui, id: &str) {
        egui::TopBottomPanel::bottom(egui::Id::new(("saisie", id)))
            .frame(Frame::NONE.inner_margin(Margin { top: 6, ..Margin::ZERO }))
            .show_separator_line(false)
            .resizable(false)
            .show_inside(ui, |ui| self.chat_footer(ui, id));
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("fil", id))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() - 6.0);
                        self.chat_history(ui);
                    });
            });
    }

    fn chat_history(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut copy = None;
        let last_reply = self.entries.iter().rposition(|e| e.role == Role::Kaze);
        for (i, entry) in self.entries.iter().enumerate() {
            ui.push_id(i, |ui| draw_entry(ui, entry));
            if Some(i) == last_reply && !self.busy() {
                let link = Label::new(muted("Copier")).sense(Sense::click());
                let resp = ui.add(link).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    copy = Some(entry.text.clone());
                }
            }
        }
        if let Some(text) = copy {
            ctx.copy_text(text);
            self.notice("Copié");
        }

        match &self.activity {
            Activity::Thinking { text, .. } if !text.is_empty() => {
                ui.add(Label::new(ink(text)).wrap());
            }
            Activity::Thinking { .. } => {
                let dots = ".".repeat(1 + (self.start.elapsed().as_millis() / 400 % 3) as usize);
                ui.label(muted(format!("Kaze réfléchit{dots}")));
            }
            Activity::Acting(what) => {
                ui.label(muted(format!("{what}…")));
            }
            Activity::None => {}
        }

        self.setup_card(ui);

        if let Some(error) = self.error.clone() {
            card(Color32::from_rgb(250, 222, 212), ZenPalette::VERMILION).show(ui, |ui| {
                ui.add(Label::new(ink(error)).wrap());
                let can_retry = matches!(self.status, Status::Ready(_)) && !self.entries.is_empty();
                if can_retry && zen_button(ui, "Réessayer", BtnKind::Primary, 0.0).clicked() {
                    self.retry(&ctx);
                }
            });
        }

        let only_greeting = !self.entries.iter().any(|e| e.role != Role::Kaze);
        if only_greeting && !self.busy() && matches!(self.status, Status::Ready(_)) {
            ui.add_space(6.0);
            ui.label(muted("Pour commencer :"));
            for suggestion in SUGGESTIONS {
                if zen_button(ui, suggestion, BtnKind::Paper, 0.0).clicked() {
                    self.send(&ctx, suggestion);
                }
            }
        }
    }

    /// Guide l'installation d'Ollama, étape par étape, sans quitter Kaze.
    fn setup_card(&mut self, ui: &mut Ui) {
        if matches!(self.status, Status::Ready(_) | Status::Unknown) || self.busy() {
            return;
        }
        let ctx = ui.ctx().clone();
        ui.add_space(6.0);
        card(Color32::from_rgb(255, 250, 236), ZenPalette::GOLD_LEAF).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(ratio) = self.pull {
                ui.label(ink(format!("Téléchargement de mon cerveau : {:.0} %", ratio * 100.0)));
                let size = Vec2::new(ui.available_width(), 12.0);
                let (bar, _) = ui.allocate_exact_size(size, Sense::hover());
                draw_pixel_bar(ui.painter(), bar, ratio, ZenPalette::JADE);
                if zen_button(ui, "Annuler", BtnKind::Paper, 0.0).clicked() {
                    self.pull_cancel.store(true, Ordering::Relaxed);
                }
                return;
            }
            match self.status {
                Status::NotInstalled => {
                    ui.add(Label::new(ink(
                        "Pour discuter, j'ai besoin d'Ollama : gratuit, et tout reste sur ton ordinateur. \
                         Installe-le, je le détecterai tout seul.",
                    )).wrap());
                    if zen_button(ui, "Télécharger Ollama", BtnKind::Primary, 0.0).clicked() {
                        let _ = platform::open_path(ollama::DOWNLOAD_URL);
                    }
                }
                Status::Stopped => {
                    ui.label(ink("Ollama est installé mais il dort."));
                    if zen_button(ui, "Réveiller Ollama", BtnKind::Primary, 0.0).clicked() {
                        self.start_server(&ctx);
                    }
                }
                Status::NoModel => {
                    ui.add(Label::new(ink(format!(
                        "Dernière étape : télécharger un modèle ({}, une seule fois).",
                        ollama::DEFAULT_MODEL_SIZE
                    ))).wrap());
                    let label = format!("Télécharger {}", ollama::DEFAULT_MODEL);
                    if zen_button(ui, &label, BtnKind::Primary, 0.0).clicked() {
                        self.start_pull(&ctx);
                    }
                }
                Status::Ready(_) | Status::Unknown => {}
            }
            ui.label(muted("Minuteurs, notes et actions marchent déjà sans lui."));
        });
    }

    fn chat_footer(&mut self, ui: &mut Ui, id: &str) {
        let ctx = ui.ctx().clone();
        if let Some(task) = self.confirm.clone() {
            self.confirm_card(ui, &task);
        }
        if let Some((text, _)) = &self.notice {
            ui.label(RichText::new(text).size(13.0).color(ZenPalette::JADE));
        }
        if self.input.starts_with('/') && !self.input.contains(' ') {
            let typed = self.input.to_lowercase();
            let mut pick = None;
            for (name, args, help) in COMMANDS.iter().filter(|c| c.0.starts_with(&typed)).take(6) {
                let text = muted(format!("{name} {args}  {help}"));
                let resp = ui
                    .add(Label::new(text).sense(Sense::click()).truncate())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    pick = Some((*name, args.is_empty()));
                }
            }
            if let Some((name, complete)) = pick {
                if complete {
                    self.input.clear();
                    self.send(&ctx, name);
                } else {
                    self.input = format!("{name} ");
                    self.focus_input = true;
                }
            }
        }

        ui.horizontal(|ui| {
            let button_w = 78.0;
            let edit = egui::TextEdit::singleline(&mut self.input)
                // Identifiant fixe : ce qui s'affiche au-dessus ne doit pas faire perdre le focus.
                .id(egui::Id::new(("champ", id)))
                .hint_text(muted("Écris à Kaze, ou / pour les commandes"))
                .font(egui::FontId::proportional(15.0))
                .text_color(ZenPalette::SUMI_INK)
                .margin(Margin::symmetric(8, 6))
                .desired_width(ui.available_width() - button_w - 24.0);
            let resp = ui.add(edit);
            if std::mem::take(&mut self.focus_input) {
                resp.request_focus();
            }
            if resp.has_focus() && self.input.is_empty() && ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                if let Some(last) = self.entries.iter().rev().find(|e| e.role == Role::User) {
                    self.input = last.text.clone();
                }
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let mut send = enter;
            if matches!(self.activity, Activity::Thinking { .. }) {
                if zen_button(ui, "Stop", BtnKind::Danger, button_w).clicked() {
                    self.stop();
                }
            } else {
                send |= zen_button(ui, "Envoyer", BtnKind::Primary, button_w).clicked();
            }
            if send {
                // Pendant une réponse, le texte tapé est conservé.
                if !self.busy() {
                    let text = std::mem::take(&mut self.input);
                    self.send(&ctx, &text);
                }
                self.focus_input = true;
            }
        });
    }

    fn confirm_card(&mut self, ui: &mut Ui, task: &Task) {
        let ctx = ui.ctx().clone();
        card(Color32::from_rgb(255, 250, 236), ZenPalette::VERMILION).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(muted("Kaze te demande l'autorisation :"));
            // Le contenu exact, jamais la reformulation du modèle.
            ScrollArea::vertical()
                .id_salt("autorisation")
                .max_height(90.0)
                .show(ui, |ui| ui.add(Label::new(ink(task.describe())).wrap()));
            ui.horizontal(|ui| {
                if zen_button(ui, "Autoriser", BtnKind::Success, 110.0).clicked() {
                    self.accept(&ctx);
                }
                if zen_button(ui, "Refuser", BtnKind::Danger, 110.0).clicked() {
                    self.refuse(&ctx);
                }
            });
        });
        ui.add_space(4.0);
    }
}

fn draw_entry(ui: &mut Ui, entry: &Entry) {
    match entry.role {
        Role::User => {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                ui.set_max_width(ui.available_width() * 0.88);
                card(Color32::from_rgb(226, 212, 180), Color32::TRANSPARENT)
                    .show(ui, |ui| ui.add(Label::new(ink(&entry.text)).wrap()));
            });
        }
        Role::Kaze => {
            ui.add(Label::new(ink(&entry.text)).wrap());
        }
        Role::Action => {
            let fill = Color32::from_rgb(238, 230, 208);
            card(fill, ZenPalette::WASHI_SHADE).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(task) = &entry.task {
                    let title = RichText::new(task.describe()).size(13.0).color(ZenPalette::JADE);
                    ui.add(Label::new(title).truncate());
                }
                draw_output(ui, &entry.text);
            });
        }
    }
    ui.add_space(3.0);
}

/// Résultat d'action, replié au-delà de quelques lignes.
fn draw_output(ui: &mut Ui, text: &str) {
    const SHORT: usize = 8;
    let total = text.lines().count();
    let id = ui.id().with("deplie");
    let open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let body = if open || total <= SHORT + 1 {
        text.to_string()
    } else {
        text.lines().take(SHORT).collect::<Vec<_>>().join("\n")
    };
    ui.add(Label::new(RichText::new(body).size(14.0).color(ZenPalette::SUMI_INK)).wrap());
    if total > SHORT + 1 {
        let label = if open {
            "Réduire".to_string()
        } else {
            format!("Tout afficher ({total} lignes)")
        };
        let link = Label::new(muted(label)).sense(Sense::click());
        if ui.add(link).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
    }
}
