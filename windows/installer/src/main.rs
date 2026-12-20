#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! OpenStudio installer / uninstaller (single binary, 100% Rust + egui).
//!
//!   OpenStudio-Setup-1.0.0.exe                 wizard: License & Terms -> Installing -> All done
//!                                              (then: [x] add Desktop shortcut  [x] Launch OpenStudio)
//!   OpenStudio-Setup-1.0.0.exe --update --dir  update flow used by the app's own "Update" button
//!   uninstall.exe                              uninstaller: keep models & runtime, or remove all
//!   ... --silent [--no-launch] [--desktop-shortcut] [--uninstall] [--keep-models] [--dir <path>]
//!
//! What gets installed (all inside one folder, default %LOCALAPPDATA%\Programs\OpenStudio):
//!   OpenStudio.exe  sana_sprint_server.py  uninstall.exe  data\  models\  runtimes\
//! plus Pictures\Library (generated images) and Start Menu / Desktop shortcuts.
//! No models or runtime are bundled — the app downloads them from its Runtimes & Models screen.

use eframe::egui;
use egui::{Color32, CornerRadius, FontId, Margin, RichText, Stroke, Vec2};
use std::io::Write as _;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

const APP_NAME: &str = "OpenStudio";
const APP_VERSION: &str = "1.8.1";
const PUBLISHER: &str = "themdc (mdc385 · Xoventic)";
const APP_EXE: &[u8] = include_bytes!("../../../dist/OpenStudio.exe");
const WORKER_PY: &[u8] = include_bytes!("../../sana_sprint_server.py");
const LOGO_PNG: &[u8] = include_bytes!("../../studio/assets/app_icon_512.png");
const LICENSE_TEXT: &str = include_str!("../../../LICENSE");
const NO_WINDOW: u32 = 0x08000000;

const ACCENT: Color32 = Color32::from_rgb(255, 169, 77);
const BG: Color32 = Color32::from_rgb(13, 14, 17);
const CARD: Color32 = Color32::from_rgb(23, 25, 29);
const BORDER: Color32 = Color32::from_rgb(50, 55, 63);
const TEXT: Color32 = Color32::from_rgb(233, 231, 227);
const MUTED: Color32 = Color32::from_rgb(150, 155, 163);
const DIM: Color32 = Color32::from_rgb(105, 110, 118);
const GREEN: Color32 = Color32::from_rgb(74, 222, 128);
const RED: Color32 = Color32::from_rgb(248, 113, 113);
const RED_BG: Color32 = Color32::from_rgb(140, 52, 52);

// ------------------------------------------------------------------ options / paths
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Install,
    Update,
    Uninstall,
}

#[derive(Clone)]
struct Opts {
    mode: Mode,
    dir: PathBuf,
    no_launch: bool,
    silent: bool,
    desktop_shortcut: Option<bool>,
    keep_models: bool,
}

fn default_install_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("Programs").join(APP_NAME)
    } else {
        std::env::var("USERPROFILE")
            .map(|u| PathBuf::from(u).join("AppData").join("Local").join("Programs").join(APP_NAME))
            .unwrap_or_else(|_| PathBuf::from(r"C:\Program Files\OpenStudio"))
    }
}
fn user_profile() -> PathBuf {
    std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(r"C:\Users\Default"))
}
fn pictures_library_dir() -> PathBuf {
    user_profile().join("Pictures").join("Library")
}
fn desktop_dir() -> PathBuf {
    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-Command", "[Environment]::GetFolderPath('Desktop')"])
        .creation_flags(NO_WINDOW)
        .output()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return PathBuf::from(s);
        }
    }
    user_profile().join("Desktop")
}
fn start_menu_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(|a| PathBuf::from(a).join("Microsoft").join("Windows").join("Start Menu").join("Programs"))
        .unwrap_or_else(|_| user_profile().join("AppData").join("Roaming").join("Microsoft").join("Windows").join("Start Menu").join("Programs"))
}

fn parse_opts() -> Opts {
    let args: Vec<String> = std::env::args().collect();
    let exe_stem = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let mut mode = if exe_stem == "uninstall" { Mode::Uninstall } else { Mode::Install };
    let mut dir: Option<PathBuf> = None;
    let mut no_launch = false;
    let mut silent = false;
    let mut desktop_shortcut = None;
    let mut keep_models = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--update" => mode = Mode::Update,
            "--uninstall" => mode = Mode::Uninstall,
            "--dir" => {
                i += 1;
                if i < args.len() {
                    dir = Some(PathBuf::from(&args[i]));
                }
            }
            "--no-launch" => no_launch = true,
            "--silent" => silent = true,
            "--no-shortcut" => desktop_shortcut = Some(false),
            "--desktop-shortcut" => desktop_shortcut = Some(true),
            "--keep-models" => keep_models = true,
            _ => {}
        }
        i += 1;
    }
    // uninstall.exe lives inside the install folder: default to that folder (works for custom dirs)
    let dir = dir.unwrap_or_else(|| {
        if exe_stem == "uninstall" {
            std::env::current_exe().ok().and_then(|p| p.parent().map(|x| x.to_path_buf())).unwrap_or_else(default_install_dir)
        } else {
            default_install_dir()
        }
    });
    Opts { mode, dir, no_launch, silent, desktop_shortcut, keep_models }
}

// ------------------------------------------------------------------ Windows integration
fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn create_shortcut(lnk: &Path, target: &Path, workdir: &Path, desc: &str) -> bool {
    if let Some(p) = lnk.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Description='{}';$s.Save()",
        ps_quote(&lnk.display().to_string()),
        ps_quote(&target.display().to_string()),
        ps_quote(&workdir.display().to_string()),
        ps_quote(&target.display().to_string()),
        ps_quote(desc)
    );
    Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn reg_add(key: &str, name: &str, ty: &str, val: &str) {
    let _ = Command::new("reg")
        .args(["add", key, "/v", name, "/t", ty, "/d", val, "/f"])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn register_uninstall(dir: &Path) {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenStudio";
    let size_kb = (APP_EXE.len() / 1024 + 64).to_string();
    reg_add(key, "DisplayName", "REG_SZ", APP_NAME);
    reg_add(key, "DisplayVersion", "REG_SZ", APP_VERSION);
    reg_add(key, "Publisher", "REG_SZ", PUBLISHER);
    reg_add(key, "DisplayIcon", "REG_SZ", &format!("{},0", dir.join("OpenStudio.exe").display()));
    reg_add(key, "InstallLocation", "REG_SZ", &dir.display().to_string());
    reg_add(key, "UninstallString", "REG_SZ", &format!("\"{}\"", dir.join("uninstall.exe").display()));
    reg_add(key, "NoModify", "REG_DWORD", "1");
    reg_add(key, "NoRepair", "REG_DWORD", "1");
    reg_add(key, "EstimatedSize", "REG_DWORD", &size_kb);
}

fn unregister_uninstall() {
    let _ = Command::new("reg")
        .args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenStudio", "/f"])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn kill_openstudio() {
    let _ = Command::new("taskkill")
        .args(["/IM", "OpenStudio.exe", "/F"])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Ask any python.exe that lives inside `<dir>\runtimes` to stop (ComfyUI / SANA worker).
fn kill_runtime_processes(dir: &Path) {
    let pat = format!("{}\\runtimes\\*", dir.display()).replace('\'', "''");
    let ps = format!(
        "Get-CimInstance Win32_Process | Where-Object {{ $_.ExecutablePath -like '{}' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
        pat
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

// ------------------------------------------------------------------ installer core
enum Msg {
    Step(String),
    Finished(Result<(), String>),
}

fn install_to(dir: &Path, tx: &Sender<Msg>, _update: bool) -> Result<(), String> {
    let _ = tx.send(Msg::Step("Closing a running OpenStudio (if any)".into()));
    kill_openstudio();
    thread::sleep(Duration::from_millis(700));
    let _ = tx.send(Msg::Step(format!("Creating the app folder  {}", dir.display())));
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let _ = tx.send(Msg::Step("Creating Pictures\\Library for your generated images".into()));
    std::fs::create_dir_all(pictures_library_dir()).map_err(|e| format!("Cannot create {}: {e}", pictures_library_dir().display()))?;
    let _ = tx.send(Msg::Step("Copying the application files".into()));
    std::fs::write(dir.join("OpenStudio.exe"), APP_EXE).map_err(|e| format!("Cannot write OpenStudio.exe: {e}"))?;
    std::fs::write(dir.join("sana_sprint_server.py"), WORKER_PY).map_err(|e| format!("Cannot write sana_sprint_server.py: {e}"))?;
    let uninst = dir.join("uninstall.exe");
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let _ = tx.send(Msg::Step("Adding the uninstaller (uninstall.exe)".into()));
    if me != uninst {
        std::fs::copy(&me, &uninst).map_err(|e| format!("Cannot write uninstall.exe: {e}"))?;
    }
    let _ = tx.send(Msg::Step("Preparing models, runtimes and data folders".into()));
    for sub in ["data", "models", "runtimes"] {
        std::fs::create_dir_all(dir.join(sub)).map_err(|e| format!("Cannot create {}\\{sub}: {e}", dir.display()))?;
    }
    let _ = tx.send(Msg::Step("Registering OpenStudio in Windows (Apps & Features)".into()));
    register_uninstall(dir);
    let _ = tx.send(Msg::Step("Creating the Start Menu shortcut".into()));
    let target = dir.join("OpenStudio.exe");
    let _ = create_shortcut(&start_menu_dir().join("OpenStudio.lnk"), &target, dir, "OpenStudio — local AI image studio");
    Ok(())
}

fn uninstall_from(dir: &Path, keep_models: bool, tx: &Sender<Msg>) -> Result<(), String> {
    let _ = tx.send(Msg::Step("Closing OpenStudio and its runtime".into()));
    kill_openstudio();
    if !keep_models {
        kill_runtime_processes(dir);
        thread::sleep(Duration::from_millis(1000));
    } else {
        thread::sleep(Duration::from_millis(500));
    }
    let _ = tx.send(Msg::Step("Removing shortcuts and the Windows uninstall entry".into()));
    let _ = std::fs::remove_file(desktop_dir().join("OpenStudio.lnk"));
    let _ = std::fs::remove_file(start_menu_dir().join("OpenStudio.lnk"));
    unregister_uninstall();
    let mut errors: Vec<String> = Vec::new();
    if !keep_models {
        let _ = tx.send(Msg::Step("Removing the runtimes and the models".into()));
        for sub in ["runtimes", "models"] {
            let p = dir.join(sub);
            if p.exists() {
                if std::fs::remove_dir_all(&p).is_err() {
                    let _ = Command::new("cmd")
                        .args(["/C", "rmdir", "/s", "/q"])
                        .arg(&p)
                        .creation_flags(NO_WINDOW)
                        .status();
                }
                if p.exists() {
                    errors.push(format!("could not remove {}", p.display()));
                }
            }
        }
    }
    let _ = tx.send(Msg::Step("Removing the application files".into()));
    for f in ["OpenStudio.exe", "sana_sprint_server.py"] {
        let _ = std::fs::remove_file(dir.join(f));
        if dir.join(f).exists() {
            errors.push(format!("could not remove {}", f));
        }
    }
    let _ = std::fs::remove_dir_all(dir.join("data"));
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("{} — close any program using these files and try again", errors.join(" · ")))
    }
}

/// Schedule deletion of the uninstaller (/ the whole folder) a moment after this process exits.
fn schedule_self_delete(dir: &Path, keep_models: bool) {
    let uninst = dir.join("uninstall.exe");
    let cmdline = if keep_models {
        format!(
            "ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" >nul 2>&1 & rmdir \"{}\" >nul 2>&1",
            uninst.display(),
            dir.display()
        )
    } else {
        format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\" >nul 2>&1", dir.display())
    };
    // raw_arg: keep the quotes inside the command line intact (cmd /C otherwise strips them)
    let _ = Command::new("cmd")
        .raw_arg(format!("/C {cmdline}"))
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

// ------------------------------------------------------------------ GUI
#[derive(PartialEq, Clone, Copy)]
enum Step {
    Terms,
    Progress,
    Done,
    UninstallChoose,
    UninstallDone,
    Error,
}

struct SetupApp {
    opts: Opts,
    step: Step,
    accept: bool,
    desktop_shortcut: bool,
    launch: bool,
    keep_models: bool,
    steps_done: Vec<String>,
    cur_step: String,
    error: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    logo: Option<egui::TextureHandle>,
    kept_note: bool,
}

impl SetupApp {
    fn new(cc: &eframe::CreationContext<'_>, opts: Opts) -> Self {
        let (tx, rx) = mpsc::channel();
        let logo = image::load_from_memory(LOGO_PNG).ok().map(|img| {
            let rgba = img.to_rgba8();
            let col = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            cc.egui_ctx.load_texture("setup_logo", col, egui::TextureOptions::LINEAR)
        });
        let ctx = cc.egui_ctx.clone();
        let mut v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = BG;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(96, 66, 30);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.hovered.bg_fill = Color32::from_rgb(38, 41, 48);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(80, 86, 96));
        let mut style = egui::Style::default();
        style.visuals = v;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(16.0, 9.0);
        style.spacing.interact_size.y = 36.0;
        ctx.all_styles_mut(move |s| {
            *s = style.clone();
        });
        let step = match opts.mode {
            Mode::Install => Step::Terms,
            Mode::Update => Step::Progress,
            Mode::Uninstall => Step::UninstallChoose,
        };
        let mut app = Self {
            opts,
            step,
            accept: false,
            desktop_shortcut: true,
            launch: true,
            keep_models: true,
            steps_done: Vec::new(),
            cur_step: String::new(),
            error: None,
            tx,
            rx,
            logo,
            kept_note: false,
        };
        if app.opts.mode == Mode::Update {
            app.start_install();
        }
        app
    }

    fn start_install(&mut self) {
        self.steps_done.clear();
        self.cur_step.clear();
        self.error = None;
        self.step = Step::Progress;
        let tx = self.tx.clone();
        let dir = self.opts.dir.clone();
        let update = self.opts.mode == Mode::Update;
        thread::spawn(move || {
            let res = install_to(&dir, &tx, update);
            let _ = tx.send(Msg::Finished(res));
        });
    }

    fn start_uninstall(&mut self) {
        self.steps_done.clear();
        self.cur_step.clear();
        self.error = None;
        self.step = Step::Progress;
        let tx = self.tx.clone();
        let dir = self.opts.dir.clone();
        let keep = self.keep_models;
        thread::spawn(move || {
            let res = uninstall_from(&dir, keep, &tx);
            let _ = tx.send(Msg::Finished(res));
        });
    }

    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Step(s) => {
                    if !self.cur_step.is_empty() {
                        self.steps_done.push(std::mem::take(&mut self.cur_step));
                    }
                    self.cur_step = s;
                }
                Msg::Finished(res) => {
                    if !self.cur_step.is_empty() {
                        self.steps_done.push(std::mem::take(&mut self.cur_step));
                    }
                    match (self.opts.mode, res) {
                        (Mode::Install, Ok(())) => self.step = Step::Done,
                        (Mode::Update, Ok(())) => {
                            self.step = Step::Done;
                            if !self.opts.no_launch {
                                let _ = Command::new(self.opts.dir.join("OpenStudio.exe"))
                                    .current_dir(&self.opts.dir)
                                    .stdin(Stdio::null())
                                    .stdout(Stdio::null())
                                    .stderr(Stdio::null())
                                    .spawn();
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        (Mode::Uninstall, Ok(())) => {
                            self.kept_note = self.keep_models;
                            self.step = Step::UninstallDone;
                        }
                        (_, Err(e)) => {
                            self.error = Some(e);
                            self.step = Step::Error;
                        }
                    }
                }
            }
        }
        if self.step == Step::Progress {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn big_button(ui: &mut egui::Ui, text: &str, fill: Color32, text_col: Color32, enabled: bool) -> egui::Response {
        let b = egui::Button::new(RichText::new(text).size(15.0).color(text_col))
            .fill(if enabled { fill } else { Color32::from_rgb(30, 32, 37) })
            .corner_radius(10)
            .min_size(Vec2::new(132.0, 40.0));
        ui.add_enabled(enabled, b)
    }

    fn header(&self, ui: &mut egui::Ui, title: &str, sub: &str) {
        ui.horizontal(|ui| {
            let sz = 52.0;
            if let Some(tex) = &self.logo {
                let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(sz))).corner_radius(14);
                ui.add(img);
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(24.0).color(TEXT));
                ui.label(RichText::new(sub).size(13.0).color(MUTED));
            });
        });
    }

    fn step_list(&self, ui: &mut egui::Ui) {
        for s in &self.steps_done {
            ui.horizontal(|ui| {
                ui.label(RichText::new("✓").size(14.0).color(GREEN));
                ui.label(RichText::new(s).size(13.0).color(MUTED));
            });
        }
        if !self.cur_step.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(&self.cur_step).size(13.5).color(TEXT));
            });
        }
    }
}

impl eframe::App for SetupApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain(&ctx);
        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, CornerRadius::same(0), BG);
        egui::Frame::default().fill(BG).inner_margin(Margin::same(24)).show(ui, |ui| {
            ui.set_width(screen.width() - 48.0);
            match self.step {
                Step::Terms => {
                    self.header(ui, "OpenStudio", &format!("v{APP_VERSION}  ·  by {PUBLISHER}  ·  local AI image studio for Windows"));
                    ui.add_space(8.0);
                    ui.label(RichText::new("License & Terms and Conditions").size(16.0).color(TEXT));
                    ui.add_space(2.0);
                    egui::Frame::default()
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(10)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().id_salt("terms_scroll").max_height(292.0).show(ui, |ui| {
                                ui.label(RichText::new(LICENSE_TEXT).size(12.0).monospace().color(MUTED));
                            });
                        });
                    ui.add_space(8.0);
                    ui.checkbox(
                        &mut self.accept,
                        RichText::new("I accept the Open Studio License (non-commercial use only — © themdc (mdc385 · Xoventic))").size(14.0).color(TEXT),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new("The installer adds OpenStudio to your user folder (no administrator rights needed), creates Pictures\\Library and lets you pick the official models to download inside the app. Models are not bundled.").size(12.0).color(DIM));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if Self::big_button(ui, "Install", ACCENT, Color32::from_rgb(20, 14, 6), self.accept).clicked() {
                            self.start_install();
                        }
                        if Self::big_button(ui, "Cancel", CARD, TEXT, true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
                Step::Progress => {
                    let title = match self.opts.mode {
                        Mode::Update => format!("Updating OpenStudio to v{APP_VERSION}…"),
                        Mode::Uninstall => "Uninstalling OpenStudio…".to_string(),
                        Mode::Install => format!("Installing OpenStudio v{APP_VERSION}…"),
                    };
                    self.header(ui, &title, &format!("{}", self.opts.dir.display()));
                    ui.add_space(14.0);
                    egui::Frame::default()
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(12)
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_height(300.0);
                            self.step_list(ui);
                        });
                    ui.add_space(10.0);
                    ui.label(RichText::new("This can take a few seconds. Please keep this window open.").size(12.5).color(DIM));
                }
                Step::Done => {
                    let ok = self.error.is_none();
                    let col = if ok { GREEN } else { RED };
                    ui.add_space(18.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(screen.width() - 48.0, 60.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 26.0, col.gamma_multiply(0.18));
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, if ok { "✓" } else { "!" }, FontId::proportional(28.0), col);
                    ui.add_space(4.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(if ok { "All done — OpenStudio is installed!" } else { "OpenStudio was updated" }).size(22.0).color(TEXT));
                        ui.label(RichText::new(format!("Installed in {}", self.opts.dir.display())).size(13.0).color(MUTED));
                    });
                    ui.add_space(14.0);
                    if self.opts.mode == Mode::Install {
                        egui::Frame::default()
                            .fill(CARD)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(12)
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.label(RichText::new("Before you start").size(14.0).color(TEXT));
                                ui.add_space(2.0);
                                ui.checkbox(&mut self.desktop_shortcut, RichText::new("Add a shortcut to the Desktop").size(14.5).color(TEXT));
                                ui.checkbox(&mut self.launch, RichText::new("Launch OpenStudio").size(14.5).color(TEXT));
                                ui.add_space(4.0);
                                ui.label(RichText::new("Models & runtime are not bundled: open the  Runtimes & Models  screen inside the app (download button in the title bar) to download ComfyUI and the three models with one click. Everything is stored inside the app folder.").size(12.0).color(MUTED));
                            });
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if Self::big_button(ui, "Finish", ACCENT, Color32::from_rgb(20, 14, 6), true).clicked() {
                                let target = self.opts.dir.join("OpenStudio.exe");
                                let lnk = desktop_dir().join("OpenStudio.lnk");
                                if self.desktop_shortcut {
                                    let _ = create_shortcut(&lnk, &target, &self.opts.dir, "OpenStudio — local AI image studio");
                                } else {
                                    let _ = std::fs::remove_file(&lnk);
                                }
                                if self.launch {
                                    let _ = Command::new(&target)
                                        .current_dir(&self.opts.dir)
                                        .stdin(Stdio::null())
                                        .stdout(Stdio::null())
                                        .stderr(Stdio::null())
                                        .spawn();
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("The new version is starting…").size(14.0).color(MUTED));
                        });
                    }
                }
                Step::UninstallChoose => {
                    self.header(ui, "Uninstall OpenStudio", &format!("Currently installed in {}", self.opts.dir.display()));
                    ui.add_space(14.0);
                    egui::Frame::default()
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(12)
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.label(RichText::new("How do you want to uninstall?").size(15.0).color(TEXT));
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.keep_models,
                                RichText::new("Keep the models & runtime folder (recommended — a future reinstall already has them)").size(14.0).color(TEXT),
                            );
                            ui.add_space(4.0);
                            if self.keep_models {
                                ui.label(RichText::new("The app, its shortcuts and its settings are removed. The  models\\  and  runtimes\\  folders stay inside the OpenStudio folder, so installing OpenStudio again reuses them without downloading anything.").size(12.5).color(MUTED));
                            } else {
                                ui.label(RichText::new("Everything is removed: the app, its settings, the runtime and all downloaded models (tens of GB — they would have to be downloaded again after a reinstall).").size(12.5).color(RED));
                            }
                            ui.add_space(6.0);
                            ui.label(RichText::new("Your generated images in Pictures\\Library are never deleted.").size(12.0).color(DIM));
                        });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        let label = if self.keep_models { "Uninstall (keep models)" } else { "Uninstall everything" };
                        if Self::big_button(ui, label, RED_BG, Color32::from_rgb(255, 235, 235), true).clicked() {
                            self.start_uninstall();
                        }
                        if Self::big_button(ui, "Cancel", CARD, TEXT, true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
                Step::UninstallDone => {
                    ui.add_space(24.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(screen.width() - 48.0, 60.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 26.0, GREEN.gamma_multiply(0.18));
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "✓", FontId::proportional(28.0), GREEN);
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("OpenStudio has been uninstalled").size(22.0).color(TEXT));
                        ui.add_space(4.0);
                        let note = if self.kept_note {
                            format!("Your models and runtime were kept in {}\nInstall OpenStudio again to reuse them instantly.", self.opts.dir.display())
                        } else {
                            format!("OpenStudio, its runtime and all downloaded models were removed.\nYour generated images in Pictures\\Library were kept.")
                        };
                        ui.label(RichText::new(note).size(13.5).color(MUTED));
                    });
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| {
                        if Self::big_button(ui, "Close", ACCENT, Color32::from_rgb(20, 14, 6), true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
                Step::Error => {
                    self.header(ui, "Something went wrong", &format!("{}", self.opts.dir.display()));
                    ui.add_space(14.0);
                    egui::Frame::default()
                        .fill(Color32::from_rgb(48, 24, 24))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(120, 60, 60)))
                        .corner_radius(12)
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.label(RichText::new(self.error.clone().unwrap_or_default()).size(14.0).color(Color32::from_rgb(255, 214, 214)));
                        });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if Self::big_button(ui, "Try again", ACCENT, Color32::from_rgb(20, 14, 6), true).clicked() {
                            match self.opts.mode {
                                Mode::Uninstall => self.start_uninstall(),
                                _ => self.start_install(),
                            }
                        }
                        if Self::big_button(ui, "Close", CARD, TEXT, true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let opts = parse_opts();
    // ---------- silent (scripted) mode: no window at all
    if opts.silent {
        let (tx, _rx) = mpsc::channel();
        let code = match opts.mode {
            Mode::Uninstall => match uninstall_from(&opts.dir, opts.keep_models, &tx) {
                Ok(()) => {
                    schedule_self_delete(&opts.dir, opts.keep_models);
                    0
                }
                Err(_) => 1,
            },
            _ => match install_to(&opts.dir, &tx, opts.mode == Mode::Update) {
                Ok(()) => {
                    if opts.desktop_shortcut.unwrap_or(false) {
                        let _ = create_shortcut(&desktop_dir().join("OpenStudio.lnk"), &opts.dir.join("OpenStudio.exe"), &opts.dir, "OpenStudio — local AI image studio");
                    }
                    if !opts.no_launch {
                        let _ = Command::new(opts.dir.join("OpenStudio.exe"))
                            .current_dir(&opts.dir)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                    }
                    0
                }
                Err(_) => 1,
            },
        };
        std::process::exit(code);
    }
    // ---------- GUI mode
    let title = match opts.mode {
        Mode::Install => format!("OpenStudio {APP_VERSION} Setup"),
        Mode::Update => format!("OpenStudio {APP_VERSION} Update"),
        Mode::Uninstall => "Uninstall OpenStudio".to_string(),
    };
    let icon = image::load_from_memory(LOGO_PNG)
        .ok()
        .map(|img| {
            let rgba = img.to_rgba8();
            egui::IconData { rgba: rgba.as_raw().clone(), width: rgba.width(), height: rgba.height() }
        })
        .unwrap_or_default();
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([660.0, 620.0])
            .with_min_inner_size([660.0, 620.0])
            .with_max_inner_size([660.0, 620.0])
            .with_resizable(false)
            .with_icon(icon)
            .with_title(title.clone()),
        ..Default::default()
    };
    let opts2 = opts.clone();
    let res = eframe::run_native(&title, native, Box::new(move |cc| Ok(Box::new(SetupApp::new(cc, opts2)))));
    // when the uninstall window is closed, make sure this running copy is cleaned up too
    if opts.mode == Mode::Uninstall {
        schedule_self_delete(&opts.dir, opts.keep_models);
    }
    let _ = std::io::stdout().flush();
    res
}
