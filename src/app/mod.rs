//! État de l'application et orchestration : conversation, actions, minuteurs, progression.

mod chat;
mod dojo;
mod pet;
#[cfg(test)]
mod tests;

use crate::agent::{self, Entry, Role};
use crate::config::Config;
use crate::memory::{self, MemoryBank};
use crate::ollama::{self, Quiz, Reply, Status};
use crate::platform;
use crate::progress::{rank_for, Progress, XpPath};
use crate::sprites::{load_dojo_background, PetMood, SpriteAnimator};
use crate::tasks::{self, Task};
use crate::timers::{self, Timers};
use crate::zen_ui::{install_fonts, BreathPhase, ZenPalette, ZenParticles};
use eframe::egui::{self, Color32, Pos2, TextureHandle, Vec2, ViewportCommand, WindowLevel};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use dojo::Tab;
pub use pet::IDLE_SIZE;

pub const WINDOW_TITLE: &str = "Kaze AI Pet";
const AUTONOMY_INTERVAL: Duration = Duration::from_secs(45 * 60);

/// Ce que montre la petite fenêtre de Kaze.
#[derive(Debug, Clone, Copy, PartialEq)]
enum View {
    Idle,
    Chat,
    Menu,
}

enum Activity {
    None,
    /// Le modèle répond ; `text` grandit au fil du streaming.
    Thinking {
        text: String,
        cancel: Arc<AtomicBool>,
    },
    /// Une action est en cours.
    Acting(String),
}

enum Event {
    Status(Status),
    Text(u64, String),
    TurnDone(u64, Result<Reply, ollama::Error>),
    TaskDone(Task, String),
    Quiz(Result<Quiz, String>),
    Pull(f32),
    PullDone(Result<(), String>),
}

#[derive(Default)]
struct QuizState {
    topic: String,
    loading: bool,
    current: Option<Quiz>,
    chosen: Option<usize>,
    streak: u32,
    error: Option<String>,
    asked: Vec<String>,
}

struct Zazen {
    started: Instant,
    breaths: u32,
}

impl Zazen {
    fn phase(&self) -> (BreathPhase, f32, u32) {
        BreathPhase::compute(self.started.elapsed().as_secs_f32())
    }
}

struct Popup {
    text: String,
    color: Color32,
    since: Instant,
}

pub struct App {
    cfg: Config,
    progress: Progress,
    memory: MemoryBank,
    timers: Timers,

    animator: SpriteAnimator,
    background: TextureHandle,
    particles: ZenParticles,
    start: Instant,
    popups: Vec<Popup>,

    tx: Sender<Event>,
    rx: Receiver<Event>,

    // Ollama
    status: Status,
    status_check: Option<Instant>,
    status_pending: bool,
    pull: Option<f32>,
    pull_cancel: Arc<AtomicBool>,

    // Conversation
    entries: Vec<Entry>,
    input: String,
    focus_input: bool,
    activity: Activity,
    turn: u64,
    error: Option<String>,
    notice: Option<(String, Instant)>,
    /// Actions proposées par le modèle, traitées une par une.
    proposals: VecDeque<Task>,
    /// Action en attente de l'accord de l'utilisateur.
    confirm: Option<Task>,
    /// Le modèle doit commenter le résultat des actions une fois la file vide.
    answer_needed: bool,
    unread: bool,
    last_activity: Instant,

    // Fenêtres
    view: View,
    window: pet::Window,
    roam: pet::Roam,
    dojo_open: bool,
    dojo_focus: bool,
    tab: Tab,
    zazen: Option<Zazen>,
    quiz: QuizState,
    memory_input: String,
    autostart: bool,
    last_minute_check: Instant,
    last_pat: Option<Instant>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, cfg: Config, open: Option<&str>) -> Self {
        #[cfg(target_os = "linux")]
        crate::x11::apply_window_hints(WINDOW_TITLE);
        #[cfg(target_os = "macos")]
        crate::macos::configure_window(cc);
        Self::build(&cc.egui_ctx, cfg, open)
    }

    fn build(ctx: &egui::Context, cfg: Config, open: Option<&str>) -> Self {
        install_fonts(ctx, cfg.readable_font);
        apply_style(ctx);
        ctx.set_zoom_factor(cfg.scale);
        // Le zoom se règle dans les réglages ; Ctrl +/- casserait la taille des fenêtres.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);

        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            window: pet::Window::new(cfg.anchor),
            progress: Progress::load(),
            memory: MemoryBank::load(),
            timers: Timers::load(),
            animator: SpriteAnimator::load(ctx),
            background: load_dojo_background(ctx),
            particles: ZenParticles::new(),
            start: Instant::now(),
            popups: Vec::new(),
            tx,
            rx,
            status: Status::Unknown,
            status_check: None,
            status_pending: false,
            pull: None,
            pull_cancel: Arc::default(),
            entries: agent::load_history(),
            input: String::new(),
            focus_input: true,
            activity: Activity::None,
            turn: 0,
            error: None,
            notice: None,
            proposals: VecDeque::new(),
            confirm: None,
            answer_needed: false,
            unread: false,
            last_activity: Instant::now(),
            view: View::Idle,
            roam: pet::Roam::default(),
            dojo_open: false,
            dojo_focus: false,
            tab: Tab::Home,
            zazen: None,
            quiz: QuizState {
                topic: "Culture générale".into(),
                ..Default::default()
            },
            memory_input: String::new(),
            autostart: platform::autostart_enabled(),
            last_minute_check: Instant::now(),
            last_pat: None,
            cfg,
        };
        app.daily_visit();

        if !app.cfg.intro_done {
            app.cfg.intro_done = true;
            app.cfg.save();
            app.entries.push(Entry::new(
                Role::Kaze,
                "Salut ! Je suis Kaze, je veille sur ton bureau.\n\
                 • Clic : me parler\n\
                 • Clic droit : le menu\n\
                 • Glisser : me déplacer",
            ));
            app.view = View::Chat;
        }
        match open {
            Some("chat") => app.view = View::Chat,
            Some("menu") => app.view = View::Menu,
            Some(name) => {
                if let Some(tab) = Tab::from_name(name) {
                    app.open_dojo(tab);
                }
            }
            None => {}
        }
        app
    }

    // -----------------------------------------------------------------------
    // Progression
    // -----------------------------------------------------------------------

    fn daily_visit(&mut self) {
        if let Some((xp, streak)) = self.progress.register_daily_visit() {
            let label = match streak {
                1 => "Nouvelle journée".to_string(),
                n => format!("{n} jours de suite"),
            };
            self.grant_xp(XpPath::Bushido, xp, &label);
        }
    }

    fn popup(&mut self, text: impl Into<String>, color: Color32) {
        // Décale chaque message pour qu'ils ne se superposent pas.
        let delay = Duration::from_millis(900) * self.popups.len() as u32;
        self.popups.push(Popup {
            text: text.into(),
            color,
            since: Instant::now() + delay,
        });
    }

    fn grant_xp(&mut self, path: XpPath, amount: u64, reason: &str) {
        let level = self.progress.global_level().level;
        self.progress.add_xp_with_log(path, amount, reason);
        self.popup(format!("+{amount} XP {reason}"), path.color());

        if self.progress.check_and_claim_daily_harmony() {
            for p in [XpPath::Zazen, XpPath::Eveil, XpPath::Bushido] {
                self.progress.add_xp_with_log(p, 10, "Harmonie du jour");
            }
            self.popup("+30 XP Harmonie du jour !", ZenPalette::GOLD_LEAF);
        }
        for title in self.progress.refresh_unlocked_titles() {
            self.popup(format!("Titre débloqué : {}", title.name), ZenPalette::GOLD_LEAF);
        }
        let new_level = self.progress.global_level().level;
        if new_level > level {
            self.popup(
                format!("Niveau {new_level} ! {}", rank_for(new_level).0),
                ZenPalette::GOLD_LEAF,
            );
            self.mood(PetMood::Special, 4);
        }
        self.progress.save();
    }

    fn mood(&mut self, mood: PetMood, secs: u64) {
        self.animator.set_mood(mood, Some(Duration::from_secs(secs)));
    }

    fn notice(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    // -----------------------------------------------------------------------
    // Ollama
    // -----------------------------------------------------------------------

    /// Exécute `work` hors du thread d'interface et réveille l'interface à la fin.
    fn background(&self, ctx: &egui::Context, work: impl FnOnce(&Sender<Event>) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            work(&tx);
            ctx.request_repaint();
        });
    }

    fn refresh_status(&mut self, ctx: &egui::Context) {
        if !self.status_pending {
            self.status_pending = true;
            self.status_check = Some(Instant::now());
            self.background(ctx, |tx| {
                let _ = tx.send(Event::Status(ollama::status()));
            });
        }
    }

    fn model(&self) -> Option<String> {
        match &self.status {
            Status::Ready(models) => ollama::pick_model(self.cfg.model.as_deref(), models),
            _ => None,
        }
    }

    fn start_pull(&mut self, ctx: &egui::Context) {
        self.pull = Some(0.0);
        self.error = None;
        self.pull_cancel = Arc::default();
        let cancel = self.pull_cancel.clone();
        let repaint = ctx.clone();
        self.background(ctx, move |tx| {
            let result = ollama::ensure_running().and_then(|()| {
                ollama::pull(ollama::DEFAULT_MODEL, |ratio| {
                    let _ = tx.send(Event::Pull(ratio));
                    repaint.request_repaint();
                    !cancel.load(Ordering::Relaxed)
                })
                .map_err(|e| e.to_string())
            });
            let _ = tx.send(Event::PullDone(result));
        });
    }

    fn start_server(&mut self, ctx: &egui::Context) {
        self.activity = Activity::Acting("Démarrage d'Ollama".into());
        self.background(ctx, |tx| {
            if let Err(e) = ollama::ensure_running() {
                let _ = tx.send(Event::PullDone(Err(e)));
            }
            let _ = tx.send(Event::Status(ollama::status()));
        });
    }

    // -----------------------------------------------------------------------
    // Conversation
    // -----------------------------------------------------------------------

    fn busy(&self) -> bool {
        !matches!(self.activity, Activity::None)
    }

    fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
        agent::save_history(&mut self.entries);
        self.last_activity = Instant::now();
    }

    fn send(&mut self, ctx: &egui::Context, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.busy() {
            return;
        }
        self.error = None;
        if self.confirm.is_some() {
            match text.to_lowercase().as_str() {
                "o" | "oui" | "ok" | "y" | "yes" | "vas-y" => return self.accept(ctx),
                "n" | "non" | "no" | "annule" | "stop" => return self.refuse(ctx),
                // Nouvelle demande : la proposition précédente est abandonnée.
                _ => {
                    self.confirm = None;
                    self.proposals.clear();
                    self.answer_needed = false;
                }
            }
        }
        if text.starts_with('/') {
            return self.slash(ctx, text);
        }
        self.push(Entry::new(Role::User, text));
        match agent::quick_intent(text) {
            Some(task) => self.perform(ctx, task),
            None => self.start_turn(ctx, true, None),
        }
    }

    /// Demande une réponse au modèle. `nudge` : consigne ponctuelle, absente de l'historique.
    fn start_turn(&mut self, ctx: &egui::Context, with_tools: bool, nudge: Option<&str>) {
        self.turn += 1;
        let turn = self.turn;
        let cancel = Arc::new(AtomicBool::new(false));
        self.activity = Activity::Thinking {
            text: String::new(),
            cancel: cancel.clone(),
        };
        self.animator.set_mood(PetMood::Swim, None);

        let system = agent::system_prompt(&self.memory, &self.timers, self.progress.display_title());
        let mut messages = agent::messages(system, &self.entries);
        if let Some(nudge) = nudge {
            messages.push(serde_json::json!({ "role": "user", "content": nudge }));
        }
        let wanted = self.model().or_else(|| self.cfg.model.clone());
        let repaint = ctx.clone();
        self.background(ctx, move |tx| {
            let run = || {
                ollama::ensure_running().map_err(ollama::Error::Api)?;
                let status = ollama::status();
                let model = match &status {
                    Status::Ready(models) => ollama::pick_model(wanted.as_deref(), models),
                    _ => None,
                };
                let _ = tx.send(Event::Status(status));
                let model = model
                    .ok_or_else(|| ollama::Error::Api("Il me faut d'abord un modèle.".into()))?;
                let tools = with_tools.then(agent::tools);
                ollama::chat(&model, &messages, tools.as_ref(), |text| {
                    let _ = tx.send(Event::Text(turn, text.to_string()));
                    repaint.request_repaint();
                    !cancel.load(Ordering::Relaxed)
                })
            };
            let _ = tx.send(Event::TurnDone(turn, run()));
        });
    }

    /// Bouton stop : garde ce qui a déjà été écrit.
    fn stop(&mut self) {
        self.focus_input = true;
        if let Activity::Thinking { text, cancel } =
            std::mem::replace(&mut self.activity, Activity::None)
        {
            cancel.store(true, Ordering::Relaxed);
            // Les événements restants de ce tour seront ignorés.
            self.turn += 1;
            if !text.is_empty() {
                self.push(Entry::new(Role::Kaze, format!("{text}…")));
            }
            self.mood(PetMood::Idle, 1);
        }
    }

    fn retry(&mut self, ctx: &egui::Context) {
        self.error = None;
        let after_user = self.entries.last().is_some_and(|e| e.role == Role::User);
        self.start_turn(ctx, after_user, None);
    }

    fn turn_done(&mut self, ctx: &egui::Context, result: Result<Reply, ollama::Error>) {
        self.activity = Activity::None;
        self.focus_input = true;
        match result {
            Ok(reply) => {
                self.proposals = reply
                    .calls
                    .iter()
                    .filter_map(agent::task_from_call)
                    .take(4)
                    .collect();
                if !reply.text.is_empty() {
                    self.push(Entry::new(Role::Kaze, reply.text));
                    self.unread = self.view != View::Chat;
                } else if self.proposals.is_empty() {
                    self.error = Some("Je n'ai pas su quoi répondre.".into());
                }
                self.mood(PetMood::Jump, 1);
                self.next_proposal(ctx);
            }
            Err(ollama::Error::Cancelled) => {}
            Err(e) => {
                self.error = Some(e.to_string());
                self.mood(PetMood::Idle, 1);
                self.refresh_status(ctx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------

    fn next_proposal(&mut self, ctx: &egui::Context) {
        if let Some(task) = self.proposals.pop_front() {
            self.answer_needed |= task.needs_answer();
            if self.progress.permissions.allows(&task) {
                self.perform(ctx, task);
            } else {
                self.confirm = Some(task);
                self.unread = self.view != View::Chat;
                self.mood(PetMood::Special, 3);
            }
        } else if std::mem::take(&mut self.answer_needed) {
            self.start_turn(ctx, false, None);
        }
    }

    fn accept(&mut self, ctx: &egui::Context) {
        if let Some(task) = self.confirm.take() {
            self.perform(ctx, task);
        }
    }

    fn refuse(&mut self, ctx: &egui::Context) {
        self.focus_input = true;
        if let Some(task) = self.confirm.take() {
            let mut entry = Entry::new(Role::Action, "Refusé, rien n'a été fait.");
            entry.task = Some(task);
            self.push(entry);
            self.answer_needed = false;
            self.next_proposal(ctx);
        }
    }

    /// Commande directe (bouton, menu) : l'utilisateur l'a demandée, pas de confirmation.
    fn direct(&mut self, ctx: &egui::Context, action: &str, arg: &str) {
        if !self.busy() {
            self.error = None;
            self.perform(ctx, Task::new(action, arg));
        }
    }

    fn perform(&mut self, ctx: &egui::Context, task: Task) {
        let arg = task.arg.as_str();
        // Ce qui touche l'état de Kaze se fait ici, le reste en arrière-plan.
        let output = match task.action.as_str() {
            "start_timer" => match timers::parse_timer_arg(arg) {
                Some((secs, label)) => {
                    let label = if label.is_empty() { "Minuteur" } else { label.as_str() };
                    let t = self.timers.add(secs, label, false);
                    format!("{} : {}. Je te préviens.", t.label, timers::human(secs))
                }
                None => "Je n'ai pas compris la durée. Exemple : /timer 5m Thé".into(),
            },
            "start_pomodoro" => {
                let mins = match arg {
                    "" => 25,
                    _ => timers::parse_timer_arg(arg).map_or(25, |(secs, _)| (secs / 60).clamp(1, 180)),
                };
                self.timers.add(mins * 60, "Concentration", true);
                format!("Session de {mins} minutes lancée. Bonne concentration !")
            }
            "cancel_timer" => match self.timers.cancel(arg) {
                0 => "Aucun minuteur à annuler.".into(),
                1 => "Minuteur annulé.".into(),
                n => format!("{n} minuteurs annulés."),
            },
            "list_timers" => self.timers.summary(),
            "write_note" => memory::write_note(arg),
            "read_notes" => memory::read_notes(),
            "clear_notes" => memory::clear_notes(),
            "remember" => self.memory.remember(arg),
            "copy_text" => {
                ctx.copy_text(arg.to_string());
                "Copié dans le presse-papiers.".into()
            }
            _ => {
                self.activity = Activity::Acting(task.describe());
                self.animator.set_mood(PetMood::Run, None);
                self.background(ctx, move |tx| {
                    let output = task.execute();
                    let _ = tx.send(Event::TaskDone(task, output));
                });
                return;
            }
        };
        self.task_done(ctx, task, output);
    }

    fn task_done(&mut self, ctx: &egui::Context, task: Task, output: String) {
        self.activity = Activity::None;
        self.mood(PetMood::Attack, 1);
        let mut entry = Entry::new(Role::Action, output);
        entry.task = Some(task);
        self.push(entry);

        self.progress.actions_done += 1;
        self.progress.daily_actions += 1;
        // Quelques points par jour, sans récompenser le matraquage de boutons.
        if self.progress.daily_actions <= 10 {
            self.grant_xp(XpPath::Bushido, 4, "Action");
        } else {
            self.progress.save();
        }
        self.focus_input = true;
        self.next_proposal(ctx);
    }

    // -----------------------------------------------------------------------
    // Zazen et énigmes
    // -----------------------------------------------------------------------

    fn start_zazen(&mut self) {
        self.zazen = Some(Zazen {
            started: Instant::now(),
            breaths: 0,
        });
        self.view = View::Idle;
        self.animator.set_mood(PetMood::Swim, None);
    }

    fn update_zazen(&mut self) {
        let Some(zazen) = &mut self.zazen else {
            return;
        };
        let cycles = zazen.phase().2;
        if cycles > zazen.breaths {
            // Après une mise en veille, plusieurs cycles peuvent sembler écoulés : on en compte un.
            zazen.breaths = cycles;
            self.progress.total_breaths += 1;
            self.progress.daily_breaths += 1;
            self.grant_xp(XpPath::Zazen, 2, "Souffle");
        }
    }

    fn stop_zazen(&mut self) {
        let Some(zazen) = self.zazen.take() else {
            return;
        };
        let secs = zazen.started.elapsed().as_secs();
        self.progress.meditation_secs += secs;
        self.progress.meditation_sessions += 1;
        self.progress.best_session_secs = self.progress.best_session_secs.max(secs);
        let bonus = match secs / 60 {
            0..=1 => 0,
            2..=4 => 10,
            5..=9 => 20,
            10..=19 => 35,
            _ => 60,
        };
        if bonus > 0 {
            self.grant_xp(XpPath::Zazen, bonus, "Méditation");
        } else {
            self.progress.save();
        }
        self.mood(PetMood::Jump, 2);
    }

    fn ask_quiz(&mut self, ctx: &egui::Context) {
        let wanted = self.model();
        let Some(model) = wanted else {
            self.quiz.error = Some("Il faut d'abord qu'Ollama soit prêt (onglet Discussion).".into());
            return;
        };
        self.quiz.loading = true;
        self.quiz.error = None;
        self.quiz.current = None;
        self.quiz.chosen = None;
        let topic = match self.quiz.topic.trim() {
            "" => "Culture générale".to_string(),
            t => t.to_string(),
        };
        let recent = self.quiz.asked.iter().rev().take(6).cloned().collect::<Vec<_>>();
        self.background(ctx, move |tx| {
            let result = ollama::quiz(&model, &topic, &recent, timers::now_secs());
            let _ = tx.send(Event::Quiz(result));
        });
    }

    fn answer_quiz(&mut self, choice: usize) {
        let Some(quiz) = self.quiz.current.as_ref().filter(|_| self.quiz.chosen.is_none()) else {
            return;
        };
        let correct = choice == quiz.correct_idx;
        self.quiz.chosen = Some(choice);
        self.progress.quiz_answered += 1;
        self.progress.daily_quizzes += 1;
        if correct {
            self.quiz.streak += 1;
            self.progress.quiz_correct += 1;
            self.progress.best_streak = self.progress.best_streak.max(self.quiz.streak);
            let bonus = (self.quiz.streak as u64 - 1).min(5) * 3;
            self.grant_xp(XpPath::Eveil, 15 + bonus, "Bonne réponse");
            self.mood(PetMood::Jump, 3);
        } else {
            self.quiz.streak = 0;
            self.grant_xp(XpPath::Eveil, 3, "Persévérance");
            self.mood(PetMood::Attack, 1);
        }
    }

    // -----------------------------------------------------------------------
    // Commandes
    // -----------------------------------------------------------------------

    fn open_dojo(&mut self, tab: Tab) {
        self.tab = tab;
        self.dojo_focus = self.dojo_open;
        self.dojo_open = true;
        self.view = View::Idle;
        self.focus_input = true;
    }

    fn slash(&mut self, ctx: &egui::Context, line: &str) {
        let (cmd, arg) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let arg = arg.trim();
        match cmd.to_lowercase().as_str() {
            "/timer" | "/minuteur" => self.direct(ctx, "start_timer", arg),
            "/pomo" | "/pomodoro" => self.direct(ctx, "start_pomodoro", arg),
            "/timers" => self.direct(ctx, "list_timers", ""),
            "/cancel" | "/annuler" => self.direct(ctx, "cancel_timer", arg),
            "/note" => self.direct(ctx, "write_note", arg),
            "/notes" => self.direct(ctx, "read_notes", ""),
            "/retiens" | "/remember" => self.direct(ctx, "remember", arg),
            "/sys" | "/status" => self.direct(ctx, "system_status", "overview"),
            "/top" | "/ps" => self.direct(ctx, "system_status", "processes"),
            "/net" | "/ip" => self.direct(ctx, "system_status", "network"),
            "/bat" | "/power" => self.direct(ctx, "system_status", "battery"),
            "/vol" => self.direct(ctx, "set_volume", arg),
            "/media" => self.direct(ctx, "media", arg),
            "/shot" | "/capture" => self.direct(ctx, "screenshot", ""),
            "/lock" => self.direct(ctx, "lock_screen", ""),
            "/open" | "/ouvre" => self.direct(ctx, "open_app", arg),
            "/web" => self.direct(ctx, "open_url", arg),
            "/ls" => self.direct(ctx, "list_files", arg),
            "/find" => self.direct(ctx, "find_files", arg),
            "/clip" => self.direct(ctx, "read_clipboard", ""),
            "/copy" => self.copy_last(ctx),
            "/menu" | "/dojo" | "/xp" | "/titres" => self.open_dojo(Tab::Home),
            "/chat" | "/echange" => self.open_dojo(Tab::Chat),
            "/zazen" | "/mediter" => self.start_zazen(),
            "/eveil" | "/quiz" => {
                if !arg.is_empty() {
                    self.quiz.topic = arg.to_string();
                }
                self.open_dojo(Tab::Quiz);
                if !self.quiz.loading {
                    self.ask_quiz(ctx);
                }
            }
            "/reglages" | "/settings" | "/role" | "/models" => self.open_dojo(Tab::Settings),
            "/model" if arg.is_empty() => self.open_dojo(Tab::Settings),
            "/model" => self.choose_model(arg),
            "/balade" | "/roam" => self.toggle_roaming(),
            "/sensei" | "/conseil" => self.advise(ctx),
            "/export" | "/md" => self.export(arg),
            "/clear" | "/effacer" => self.clear_chat(),
            "/quit" | "/quitter" => self.quit(ctx),
            _ => {
                let list: Vec<String> = chat::COMMANDS
                    .iter()
                    .map(|(name, args, help)| format!("{} — {help}", format!("{name} {args}").trim()))
                    .collect();
                self.entries.push(Entry::new(Role::Kaze, list.join("\n")));
            }
        }
    }

    fn choose_model(&mut self, name: &str) {
        let Status::Ready(models) = &self.status else {
            return;
        };
        match models.iter().find(|m| m.name.starts_with(name)) {
            Some(m) => {
                self.cfg.model = Some(m.name.clone());
                self.cfg.save();
                self.notice(format!("Modèle : {}", self.cfg.model.as_deref().unwrap_or("")));
            }
            None => self.notice(format!("Modèle « {name} » introuvable")),
        }
    }

    fn toggle_roaming(&mut self) {
        self.cfg.roaming = !self.cfg.roaming;
        self.cfg.save();
        if !self.cfg.roaming {
            self.mood(PetMood::Idle, 1);
        }
        self.notice(if self.cfg.roaming { "Je pars en balade" } else { "Je reste ici" });
    }

    fn advise(&mut self, ctx: &egui::Context) {
        if !self.busy() && self.confirm.is_none() {
            self.error = None;
            let step = self.progress.next_step().map_or("", |s| s.0);
            let nudge = format!(
                "Prends l'initiative : donne-moi en deux phrases un conseil concret et bienveillant \
                 adapté à l'heure et au contexte. Petit geste encore à faire aujourd'hui : {step}"
            );
            self.start_turn(ctx, false, Some(&nudge));
        }
    }

    fn copy_last(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.entries.iter().rev().find(|e| e.role != Role::User) {
            ctx.copy_text(e.text.clone());
            self.notice("Copié");
        }
    }

    fn export(&mut self, name: &str) {
        match tasks::export_markdown(&self.entries, name) {
            Ok(path) => {
                let _ = platform::open_path(&path.to_string_lossy());
                self.notice(format!("Enregistré dans {}", path.display()));
            }
            Err(e) => self.notice(format!("Export impossible : {e}")),
        }
    }

    fn clear_chat(&mut self) {
        self.stop();
        self.entries.clear();
        self.proposals.clear();
        self.confirm = None;
        self.answer_needed = false;
        self.error = None;
        agent::save_history(&mut self.entries);
    }

    fn set_scale(&mut self, ctx: &egui::Context, scale: f32) {
        // L'ancre est en points : on la convertit pour que Kaze ne bouge pas à l'écran.
        self.window.rescale(self.cfg.scale / scale);
        self.cfg.scale = scale;
        self.cfg.anchor = self.window.anchor();
        self.cfg.save();
        ctx.set_zoom_factor(scale);
    }

    fn set_always_on_top(&mut self, ctx: &egui::Context) {
        let level = if self.cfg.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::WindowLevel(level));
        self.cfg.save();
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.stop_zazen();
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Close);
    }

    // -----------------------------------------------------------------------
    // Boucle
    // -----------------------------------------------------------------------

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Status(status) => {
                    self.status = status;
                    self.status_pending = false;
                    if matches!(&self.activity, Activity::Acting(l) if l.contains("Ollama")) {
                        self.activity = Activity::None;
                    }
                }
                Event::Text(turn, new) if turn == self.turn => {
                    if let Activity::Thinking { text, .. } = &mut self.activity {
                        *text = new;
                    }
                }
                Event::TurnDone(turn, result) if turn == self.turn => self.turn_done(ctx, result),
                // Tour interrompu : sa réponse n'intéresse plus personne.
                Event::Text(..) | Event::TurnDone(..) => {}
                Event::TaskDone(task, output) => self.task_done(ctx, task, output),
                Event::Quiz(result) => {
                    self.quiz.loading = false;
                    match result {
                        Ok(quiz) => {
                            self.quiz.asked.push(quiz.question.clone());
                            self.quiz.current = Some(quiz);
                        }
                        Err(e) => self.quiz.error = Some(e),
                    }
                }
                Event::Pull(ratio) => self.pull = Some(ratio),
                Event::PullDone(result) => {
                    self.pull = None;
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                    self.refresh_status(ctx);
                }
            }
        }
    }

    fn handle_timers(&mut self) {
        for timer in self.timers.take_expired() {
            let (title, text) = if timer.is_pomodoro {
                self.progress.pomodoros_done += 1;
                self.progress.daily_actions += 1;
                self.grant_xp(XpPath::Bushido, 30, "Concentration");
                ("Session terminée", "Bravo ! Lève-toi, étire-toi, respire un peu.".to_string())
            } else {
                self.progress.timers_done += 1;
                self.grant_xp(XpPath::Bushido, 6, "Minuteur");
                ("C'est l'heure", format!("{} : c'est l'heure !", timer.label))
            };
            platform::notify(title, &text);
            self.push(Entry::new(Role::Kaze, text));
            self.unread = self.view != View::Chat;
            self.mood(PetMood::Jump, 6);
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        self.handle_events(ctx);
        self.handle_timers();
        self.update_zazen();

        // Tant qu'Ollama n'est pas prêt, on surveille son arrivée ; ensuite, vérification rare.
        let every = if matches!(self.status, Status::Ready(_)) { 120 } else { 4 };
        if self.status_check.is_none_or(|t| t.elapsed().as_secs() >= every) && self.pull.is_none() {
            self.refresh_status(ctx);
        }
        if self.last_minute_check.elapsed() >= Duration::from_secs(60) {
            self.last_minute_check = Instant::now();
            self.daily_visit();
        }
        if self.progress.sensei_autonomy
            && self.last_activity.elapsed() >= AUTONOMY_INTERVAL
            && self.zazen.is_none()
            && matches!(self.status, Status::Ready(_))
        {
            self.last_activity = Instant::now();
            self.advise(ctx);
        }
        self.popups.retain(|p| p.since.elapsed().as_secs_f32() < 2.8);
        if self.notice.as_ref().is_some_and(|n| n.1.elapsed().as_secs() >= 4) {
            self.notice = None;
        }
    }

    fn save_anchor(&mut self) {
        if self.cfg.anchor != self.window.anchor() {
            self.cfg.anchor = self.window.anchor();
            self.cfg.save();
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop();
        self.pull_cancel.store(true, Ordering::Relaxed);
        self.save_anchor();
        self.progress.save();
        ollama::stop_own_server();
    }
}

impl App {
    fn frame(&mut self, ctx: &egui::Context) {
        self.tick(ctx);
        self.pet_window(ctx);
        if self.dojo_open {
            self.dojo_window(ctx);
        }

        let lively = self.busy()
            || self.zazen.is_some()
            || self.pull.is_some()
            || self.view != View::Idle
            || !self.popups.is_empty()
            || self.roam.moving();
        let wait = if lively { 33 } else { 90 };
        ctx.request_repaint_after(Duration::from_millis(wait));
    }
}

fn apply_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = Color32::from_rgb(28, 32, 46);
    // Champs de saisie : papier clair, texte encre.
    visuals.extreme_bg_color = Color32::from_rgb(255, 250, 236);
    visuals.selection.bg_fill = Color32::from_rgb(214, 166, 68);
    visuals.selection.stroke.color = ZenPalette::SUMI_INK;
    visuals.hyperlink_color = ZenPalette::CYAN_SPIRIT;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size = font.size.max(14.0);
        }
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.interaction.tooltip_delay = 0.4;
    });
}

/// Textes flottants (« +4 XP ») qui montent en s'effaçant.
fn draw_popups(popups: &[Popup], painter: &egui::Painter, base: Pos2) {
    let now = Instant::now();
    for p in popups.iter().filter(|p| p.since <= now) {
        let age = (now - p.since).as_secs_f32();
        let alpha = (1.0 - age / 2.8).clamp(0.0, 1.0);
        crate::zen_ui::draw_outlined_text(
            painter,
            base - Vec2::new(0.0, age * 24.0),
            egui::Align2::CENTER_CENTER,
            &p.text,
            14.0,
            p.color.gamma_multiply(alpha),
        );
    }
}
