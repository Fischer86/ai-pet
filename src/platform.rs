//! Tout ce qui dépend du système d'exploitation (Linux, macOS, Windows).

use serde::{de::DeserializeOwned, Serialize};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sysinfo::{Disks, ProcessesToUpdate, System};

pub const APP_NAME: &str = "Kaze";
const ICON: &[u8] = include_bytes!("../assets/icon.png");

// ---------------------------------------------------------------------------
// Processus
// ---------------------------------------------------------------------------

/// `Command` qui n'ouvre pas de console noire sous Windows.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Lance un programme sans l'attendre, et sans laisser de processus zombie.
pub fn spawn_detached(mut cmd: Command) -> Result<(), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub struct Output {
    pub text: String,
    pub success: bool,
    pub timed_out: bool,
}

/// Exécute un programme en limitant sa durée. Les sorties sont lues en parallèle pour
/// ne jamais bloquer sur un tube plein.
pub fn run(mut cmd: Command, timeout: Duration) -> Result<Output, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;

    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(1 << 20).read_to_end(&mut buf);
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).trim().to_string());
        });
        rx
    }
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());

    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if start.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    // Un petit-fils peut garder le tube ouvert : on n'attend pas indéfiniment.
    let grace = Duration::from_millis(500);
    let out = out.recv_timeout(grace).unwrap_or_default();
    let err = err.recv_timeout(grace).unwrap_or_default();
    Ok(Output {
        text: [out, err]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        success: !timed_out && status.is_some_and(|s| s.success()),
        timed_out,
    })
}

/// Sortie d'une petite commande système, ou `None` si elle échoue.
pub fn capture(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = command(program);
    cmd.args(args);
    run(cmd, Duration::from_secs(5))
        .ok()
        .filter(|o| o.success)
        .map(|o| o.text)
}

/// Cherche un exécutable dans le PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) && !name.contains('.') {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

/// Une app lancée depuis le Finder n'hérite pas du PATH du terminal : sans ceci,
/// `ollama` et les outils Homebrew sont introuvables.
/// À appeler au tout début de `main`, avant de créer le moindre thread.
pub fn fix_gui_path() {
    if cfg!(target_os = "macos") {
        let current = std::env::var("PATH").unwrap_or_default();
        let mut dirs: Vec<&str> = current.split(':').filter(|d| !d.is_empty()).collect();
        for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin"] {
            if !dirs.contains(&extra) {
                dirs.push(extra);
            }
        }
        std::env::set_var("PATH", dirs.join(":"));
    }
}

// ---------------------------------------------------------------------------
// Dossiers et fichiers
// ---------------------------------------------------------------------------

pub fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// Dossier de données : `~/.local/share/ai-pet`, `~/Library/Application Support/ai-pet`
/// ou `%APPDATA%\ai-pet`. `KAZE_DATA_DIR` permet d'en choisir un autre.
pub fn data_dir() -> PathBuf {
    let env_dir = |var: &str| std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        env_dir("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
    } else if cfg!(target_os = "macos") {
        home_dir().join("Library").join("Application Support")
    } else {
        env_dir("XDG_DATA_HOME").unwrap_or_else(|| home_dir().join(".local").join("share"))
    };
    let dir = env_dir("KAZE_DATA_DIR").unwrap_or_else(|| base.join("ai-pet"));
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Remplace un fichier sans jamais le laisser à moitié écrit.
pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)
}

pub fn load_json<T: DeserializeOwned>(name: &str) -> Option<T> {
    let path = data_dir().join(name);
    let text = fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(e) => {
            // On garde l'original : il sera sinon écrasé à la prochaine sauvegarde.
            eprintln!("{name} illisible ({e}), copie conservée dans {name}.corrompu");
            let _ = fs::copy(&path, path.with_extension("json.corrompu"));
            None
        }
    }
}

pub fn save_json<T: Serialize + ?Sized>(name: &str, value: &T) {
    if let Ok(json) = serde_json::to_string_pretty(value) {
        if let Err(e) = write_atomic(&data_dir().join(name), &json) {
            eprintln!("Impossible d'enregistrer {name} : {e}");
        }
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim();
    if path.is_empty() || path == "~" {
        home_dir()
    } else if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        home_dir().join(rest)
    } else {
        // Un chemin relatif n'a pas de sens pour une app de bureau : on part du dossier personnel.
        home_dir().join(path)
    }
}

// ---------------------------------------------------------------------------
// Intégration au bureau
// ---------------------------------------------------------------------------

pub fn window_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(ICON)
        .expect("icône embarquée valide")
        .to_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}

/// Ouvre un fichier, un dossier ou une URL avec l'application par défaut.
pub fn open_path(target: &str) -> Result<(), String> {
    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = command("open");
    } else if cfg!(windows) {
        // Pas de `cmd /C start` : il interpréterait les `&` contenus dans les URL.
        cmd = command("rundll32.exe");
        cmd.arg("url.dll,FileProtocolHandler");
    } else {
        cmd = command("xdg-open");
    }
    cmd.arg(target);
    spawn_detached(cmd)
}

pub fn notify(title: &str, body: &str) {
    let cmd = if cfg!(target_os = "macos") {
        // Les textes passent en arguments : aucun échappement AppleScript à gérer.
        let mut c = command("osascript");
        c.args(["-e", "on run argv"])
            .args([
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv) sound name \"Glass\"",
            ])
            .args(["-e", "end run", "--", title, body]);
        c
    } else if cfg!(windows) {
        let mut c = command("powershell");
        c.args([
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; $n.Visible = $true; \
             $n.ShowBalloonTip(5000, $env:KAZE_TITLE, $env:KAZE_BODY, 'None'); \
             Start-Sleep 6; $n.Dispose()",
        ])
        .env("KAZE_TITLE", title)
        .env("KAZE_BODY", body);
        c
    } else {
        let icon = data_dir().join("icon.png");
        if !icon.exists() {
            let _ = fs::write(&icon, ICON);
        }
        let mut c = command("notify-send");
        c.arg(format!("--app-name={APP_NAME}"))
            .arg(format!("--icon={}", icon.display()))
            .args(["--", title, body]);
        c
    };
    if let Err(e) = spawn_detached(cmd) {
        eprintln!("Notification impossible : {e}");
    }
}

pub fn clipboard_text() -> Option<String> {
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

// --- Lancement à l'ouverture de session ---

fn autostart_file() -> PathBuf {
    if cfg!(target_os = "macos") {
        home_dir().join("Library/LaunchAgents/io.github.fischer86.kaze.plist")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map_or_else(home_dir, PathBuf::from)
            .join("Microsoft/Windows/Start Menu/Programs/Startup/Kaze.vbs")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| home_dir().join(".config"), PathBuf::from)
            .join("autostart/ai-pet.desktop")
    }
}

pub fn autostart_enabled() -> bool {
    autostart_file().exists()
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let file = autostart_file();
    if !enabled {
        return fs::remove_file(file).map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(file, autostart_content(&exe.to_string_lossy())).map_err(|e| e.to_string())
}

fn autostart_content(exe: &str) -> String {
    if cfg!(target_os = "macos") {
        let exe = exe.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>Label</key><string>io.github.fischer86.kaze</string>\n\
             <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
             <key>RunAtLoad</key><true/>\n\
             </dict></plist>\n"
        )
    } else if cfg!(windows) {
        format!("CreateObject(\"WScript.Shell\").Run \"\"\"{exe}\"\"\", 0, False\r\n")
    } else {
        format!(
            "[Desktop Entry]\nType=Application\nName={APP_NAME}\nExec=\"{exe}\"\n\
             Icon=ai-pet\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        )
    }
}

// ---------------------------------------------------------------------------
// État du système
// ---------------------------------------------------------------------------

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn os_label() -> String {
    let name = if cfg!(target_os = "macos") {
        "macOS".to_string()
    } else {
        System::name().unwrap_or_else(|| std::env::consts::OS.into())
    };
    let version = System::os_version().unwrap_or_default();
    format!("{name} {version}").trim().to_string()
}

pub fn system_overview() -> String {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_cpu_usage();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    sys.refresh_cpu_usage();

    let used = sys.used_memory() as f64 / GB;
    let total = sys.total_memory() as f64 / GB;
    let up = System::uptime();
    let mut lines = vec![
        format!("Système : {}", os_label()),
        format!(
            "Processeur : {:.0} % ({} cœurs)",
            sys.global_cpu_usage(),
            sys.cpus().len()
        ),
        format!(
            "Mémoire : {used:.1} / {total:.1} Go ({:.0} %)",
            used / total.max(0.1) * 100.0
        ),
    ];
    if let Some(disk) = main_disk() {
        lines.push(format!("Disque : {disk}"));
    }
    lines.push(format!("Allumé depuis : {} h {:02}", up / 3600, up / 60 % 60));
    lines.join("\n")
}

fn main_disk() -> Option<String> {
    let disks = Disks::new_with_refreshed_list();
    let disk = disks
        .list()
        .iter()
        .find(|d| matches!(d.mount_point().to_str(), Some("/" | "C:\\")))
        .or_else(|| disks.list().first())?;
    let total = disk.total_space() as f64 / GB;
    let free = disk.available_space() as f64 / GB;
    Some(format!("{free:.0} Go libres sur {total:.0}"))
}

/// Applications les plus gourmandes, processus de même nom additionnés.
pub fn top_processes() -> String {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut by_name = std::collections::HashMap::<String, u64>::new();
    for p in sys.processes().values() {
        if p.thread_kind().is_none() {
            *by_name
                .entry(p.name().to_string_lossy().into_owned())
                .or_default() += p.memory();
        }
    }
    let mut list: Vec<_> = by_name.into_iter().collect();
    list.sort_by_key(|(_, mem)| std::cmp::Reverse(*mem));
    let total = sys.total_memory().max(1) as f64;
    list.iter()
        .take(7)
        .map(|(name, mem)| {
            format!(
                "{name} : {:.1} Go ({:.0} %)",
                *mem as f64 / GB,
                *mem as f64 / total * 100.0
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn network_info() -> String {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut lines: Vec<String> = networks
        .iter()
        .filter_map(|(name, data)| {
            let ips: Vec<String> = data
                .ip_networks()
                .iter()
                .filter(|ip| ip.addr.is_ipv4() && !ip.addr.is_loopback())
                .map(|ip| ip.addr.to_string())
                .collect();
            (!ips.is_empty()).then(|| format!("{name} : {}", ips.join(", ")))
        })
        .collect();
    lines.sort();
    if lines.is_empty() {
        "Aucune connexion réseau active.".into()
    } else {
        lines.join("\n")
    }
}

pub fn battery_info() -> String {
    let none = || "Aucune batterie détectée (secteur).".to_string();
    if cfg!(target_os = "macos") {
        // « -InternalBattery-0 (id=…)	85%; discharging; 4:12 remaining present: true »
        let Some(text) = capture("pmset", &["-g", "batt"]) else {
            return none();
        };
        let Some(line) = text.lines().find(|l| l.contains('%')) else {
            return none();
        };
        let detail = line.split('\t').nth(1).unwrap_or(line);
        let mut parts = detail.split(';').map(str::trim);
        let percent = parts.next().unwrap_or("?").replace('%', " %");
        let state = match parts.next().unwrap_or("") {
            "discharging" => "sur batterie",
            "charging" => "en charge",
            "charged" => "chargée",
            _ => "sur secteur",
        };
        return format!("Batterie : {percent} ({state})");
    }
    if cfg!(windows) {
        return capture(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_Battery).EstimatedChargeRemaining",
            ],
        )
        .filter(|s| !s.is_empty())
        .map_or_else(none, |s| format!("Batterie : {s} %"));
    }
    let read = |p: PathBuf| fs::read_to_string(p).ok().map(|s| s.trim().to_string());
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return none();
    };
    let lines: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let capacity = read(path.join("capacity"))?;
            let state = match read(path.join("status")).as_deref() {
                Some("Charging") => "en charge",
                Some("Discharging") => "sur batterie",
                Some("Full") => "chargée",
                _ => "état inconnu",
            };
            Some(format!(
                "{} : {capacity} % ({state})",
                e.file_name().to_string_lossy()
            ))
        })
        .collect();
    if lines.is_empty() {
        none()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn run_stops_at_timeout_and_captures_output() {
        let mut cmd = command("sh");
        cmd.args(["-c", "echo bonjour; echo oups >&2"]);
        let out = run(cmd, Duration::from_secs(5)).unwrap();
        assert!(out.success && out.text.contains("bonjour") && out.text.contains("oups"));

        let mut cmd = command("sleep");
        cmd.arg("30");
        let start = Instant::now();
        let out = run(cmd, Duration::from_millis(200)).unwrap();
        assert!(out.timed_out && !out.success);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn paths_expand_from_home() {
        assert_eq!(expand_tilde("~"), home_dir());
        assert_eq!(expand_tilde("~/a"), home_dir().join("a"));
        assert_eq!(expand_tilde("Documents"), home_dir().join("Documents"));
    }

    #[test]
    fn system_queries_answer() {
        assert!(system_overview().contains("Mémoire"));
        assert!(!top_processes().is_empty());
        assert!(!network_info().is_empty());
        assert!(!battery_info().is_empty());
    }
}
