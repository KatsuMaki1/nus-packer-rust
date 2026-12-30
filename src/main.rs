//! La fenêtre de NUS Packer. Sans fenêtre : nus-packer-cli.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, vec2, Align, Align2, Color32, FontFamily, FontId, Frame, Layout, Margin, RichText, Rounding, ScrollArea, Sense, Stroke, TextStyle, TextureHandle, Ui};
use nus_packer::newgame::{self, NewGame, Pic};
use nus_packer::pack::{self, Job, Plan, Report};
use nus_packer::{dashed, safe_name, warning, Res};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering::Relaxed, mpsc, Arc};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- apparence

#[derive(Clone, Copy)]
struct Pal { back: Color32, card: Color32, input: Color32, ink: Color32, muted: Color32, line: Color32, accent: Color32, on_accent: Color32, good: Color32, warn: Color32, bad: Color32 }

const fn c(v: u32) -> Color32 { Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }
const LIGHT: Pal = Pal { back: c(0xECEFF1), card: c(0xFFFFFF), input: c(0xF6F8F9), ink: c(0x1B2229), muted: c(0x5C6771), line: c(0xCFD6DB), accent: c(0x007EA8), on_accent: c(0xFFFFFF), good: c(0x1D7A46), warn: c(0x8A5A00), bad: c(0xB3261E) };
const DARK: Pal = Pal { back: c(0x14181B), card: c(0x1D2226), input: c(0x14181B), ink: c(0xE6EAED), muted: c(0x9AA5AE), line: c(0x343C43), accent: c(0x3DB9E2), on_accent: c(0x06212B), good: c(0x6CCB93), warn: c(0xE5B454), bad: c(0xF28B82) };

fn pal(ui: &Ui) -> Pal { if ui.visuals().dark_mode { DARK } else { LIGHT } }
fn semi() -> FontFamily { FontFamily::Name("semi".into()) }
fn strong(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).font(FontId::new(size, semi())) }

fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut families = vec![(FontFamily::Name("semi".into()), "C:/Windows/Fonts/seguisb.ttf"), (FontFamily::Proportional, "C:/Windows/Fonts/segoeui.ttf")];
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(semi(), fallback);
    for (family, path) in families.drain(..) {
        if let Ok(d) = std::fs::read(path) {
            fonts.font_data.insert(path.into(), egui::FontData::from_owned(d));
            fonts.families.get_mut(&family).unwrap().insert(0, path.into());
        }
    }
    ctx.set_fonts(fonts);
    for (theme, p) in [(egui::Theme::Light, LIGHT), (egui::Theme::Dark, DARK)] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [(TextStyle::Heading, FontId::new(24.0, semi())), (TextStyle::Body, FontId::proportional(14.0)), (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.5)), (TextStyle::Monospace, FontId::monospace(13.0))].into();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(12.0, 6.0);
            s.spacing.interact_size.y = 30.0;
            let v = &mut s.visuals;
            v.panel_fill = p.back;
            v.window_fill = p.card;
            v.extreme_bg_color = p.input;
            v.window_rounding = Rounding::same(10.0);
            v.window_stroke = Stroke::new(1.0_f32, p.line);
            v.override_text_color = Some(p.ink);
            v.hyperlink_color = p.accent;
            v.selection.bg_fill = p.accent.gamma_multiply(0.35);
            v.selection.stroke = Stroke::new(1.5_f32, p.accent);
            for (w, fill, stroke) in [(&mut v.widgets.noninteractive, p.card, p.line), (&mut v.widgets.inactive, p.card, p.line), (&mut v.widgets.hovered, p.input, p.accent),
                (&mut v.widgets.active, p.line, p.accent), (&mut v.widgets.open, p.input, p.line)] {
                w.bg_fill = fill;
                w.weak_bg_fill = fill;
                w.bg_stroke = Stroke::new(1.0_f32, stroke);
                w.fg_stroke = Stroke::new(1.0_f32, p.ink);
                w.rounding = Rounding::same(6.0);
                w.expansion = 0.0;
            }
        });
    }
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let p = pal(ui);
    Frame::none().fill(p.card).rounding(10.0).inner_margin(Margin::same(16.0)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) });
}

fn small(ui: &mut Ui, t: impl Into<String>, color: Color32) -> egui::Response { ui.add(egui::Label::new(RichText::new(t).small().color(color)).wrap()) }

fn primary(ui: &mut Ui, t: &str, on: bool) -> bool {
    let p = pal(ui);
    ui.add_enabled(on, egui::Button::new(strong(t, 15.0).color(p.on_accent)).fill(p.accent).stroke(Stroke::NONE).min_size(vec2(170.0, 38.0))).clicked()
}

/// Un message encadré d'une barre de couleur.
fn notice(ui: &mut Ui, color: Color32, title: &str, text: &str, add: impl FnOnce(&mut Ui)) {
    let p = pal(ui);
    let r = Frame::none().fill(p.card).rounding(10.0).inner_margin(Margin { left: 20.0, right: 16.0, top: 12.0, bottom: 12.0 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(strong(title, 15.0).color(color));
        if !text.is_empty() { ui.add(egui::Label::new(text).wrap()); }
        add(ui);
    }).response.rect;
    let bar = egui::Rect::from_min_max(r.min, egui::pos2(r.min.x + 6.0, r.max.y));
    ui.painter().rect_filled(bar, Rounding { nw: 10.0, sw: 10.0, ne: 0.0, se: 0.0 }, color);
}

fn size(n: u64) -> String {
    match n {
        0..=999 => format!("{n} o"),
        1_000..=999_999 => format!("{:.0} Ko", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} Mo", n as f64 / 1e6),
        _ => format!("{:.2} Go", n as f64 / 1e9),
    }.replace('.', ",")
}

fn count(n: usize, one: &str) -> String { format!("{n} {one}{}", if n > 1 { "s" } else { "" }) }

#[derive(Clone, Copy)]
enum Pick { None, Folder, File(&'static str, &'static [&'static str]) }
const PICTURE: Pick = Pick::File("Images", &["png", "jpg", "jpeg", "bmp", "webp", "tga"]);
const LABEL: f32 = 132.0;

/// Une ligne du formulaire : nom, valeur, bouton pour choisir, et dessous une aide ou ce qui ne va pas.
fn field(ui: &mut Ui, label: &str, value: &mut String, pick: Pick, hint: &str, bad: Option<&str>) {
    ui.horizontal(|ui| {
        let l = ui.allocate_ui_with_layout(vec2(LABEL, 30.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(LABEL); ui.label(label) }).inner;
        let button = if matches!(pick, Pick::None) { 0.0 } else { 88.0 };
        let edit = egui::TextEdit::singleline(value).desired_width(ui.available_width() - button - 18.0).margin(Margin::symmetric(8.0, 6.0));
        ui.add(edit).labelled_by(l.id);
        if button > 0.0 && ui.add_sized([80.0, 30.0], egui::Button::new("Choisir")).on_hover_text(format!("Choisir : {label}")).clicked() {
            let mut d = rfd::FileDialog::new();
            if let Some(dir) = Path::new(&clean(value)).ancestors().find(|a| a.is_dir()) { d = d.set_directory(dir); }
            let got = match pick { Pick::File(n, ext) => d.add_filter(n, ext).add_filter("Tous les fichiers", &["*"]).pick_file(), _ => d.pick_folder() };
            if let Some(f) = got { *value = f.display().to_string(); }
        }
    });
    // La fin d'un long chemin ne se voit pas dans la case : le nom du fichier est répété dessous.
    let file = if matches!(pick, Pick::File(..)) { Path::new(&clean(value)).file_name().map(|n| n.to_string_lossy().into_owned()) } else { None };
    let p = pal(ui);
    match (bad, file) {
        (Some(b), _) => under(ui, b, p.bad),
        (_, Some(f)) => under(ui, &format!("{f} · {hint}"), p.muted),
        _ => under(ui, hint, p.muted),
    }
}

/// Une petite ligne juste sous un champ.
fn under(ui: &mut Ui, text: &str, color: Color32) {
    if text.is_empty() { return; }
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 16.0;
        ui.add_space(-5.0);
        ui.horizontal(|ui| { ui.add_space(LABEL + 10.0); small(ui, text, color); });
    });
}

/// Un chemin collé depuis l'Explorateur a souvent des guillemets.
fn clean(s: &str) -> String { s.trim().trim_matches('"').to_string() }
fn some(s: &str) -> Option<String> { Some(clean(s)).filter(|s| !s.is_empty()) }

fn reveal(path: &Path) {
    let tool = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(tool).arg(path).spawn();
}

// ---------------------------------------------------------------- travail en arrière-plan

/// Une valeur calculée à côté de l'interface, refaite quand son entrée change.
struct Lazy<T> { input: String, rx: Option<mpsc::Receiver<Res<T>>>, value: Option<Res<T>> }

impl<T> Default for Lazy<T> { fn default() -> Self { Lazy { input: String::new(), rx: None, value: None } } }

impl<T: Send + 'static> Lazy<T> {
    fn poll(&mut self, ctx: &egui::Context, input: &str, f: impl FnOnce(&str) -> Res<T> + Send + 'static) {
        if self.input != input {
            *self = Lazy { input: input.into(), rx: None, value: None };
            if !input.is_empty() { self.rx = Some(spawn(ctx, { let i = input.to_string(); move || f(&i) })); }
        }
        if let Some(Ok(v)) = self.rx.as_ref().map(|r| r.try_recv()) { self.value = Some(v); self.rx = None; }
    }
    fn ok(&self) -> Option<&T> { self.value.as_ref()?.as_ref().ok() }
    fn err(&self) -> Option<&str> { self.value.as_ref()?.as_ref().err().map(String::as_str) }
}

fn spawn<T: Send + 'static>(ctx: &egui::Context, f: impl FnOnce() -> Res<T> + Send + 'static) -> mpsc::Receiver<Res<T>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("Erreur interne du programme.".into()));
        let _ = tx.send(r);
        ctx.request_repaint();
    });
    rx
}

enum Done { Made(PathBuf, u64), Packed(PathBuf, u64, usize, Duration), Checked(Report) }

struct Run { page: Page, job: Arc<Job>, rx: mpsc::Receiver<Res<Done>>, start: Instant, phase: (u8, Instant) }

// ---------------------------------------------------------------- l'application

#[derive(Clone, Copy, PartialEq)]
enum Page { New, Pack, Check }

#[derive(Default)]
struct Form { name: String, by: String, id: String, rpx: String, content: String, icon: String, tv: String, gamepad: String, logo: String, sound: String, place: String }

struct App {
    page: Page,
    form: Form,
    folder: String,
    place: String,
    key: String,
    show_key: bool,
    accept: bool,
    package: String,
    original: String,
    filter: String,
    part: usize,
    code: Lazy<u64>,
    content: Lazy<(usize, u64)>,
    sound: Lazy<f32>,
    pics: [Lazy<egui::ColorImage>; 4],
    textures: [Option<(String, TextureHandle)>; 4],
    plan: Lazy<Plan>,
    plan_icon: Option<(String, Option<TextureHandle>)>,
    run: Option<Run>,
    results: [Option<Res<Done>>; 3],
    closing: bool,
    /// Le résultat vient d'arriver : le faire défiler dans la vue.
    fresh: bool,
}

/// Ce qu'on fait d'un fichier déposé sur la fenêtre.
#[derive(Debug, PartialEq)]
enum Drop { Game, Package, Content, Rpx, Sound, Icon, Screen, Logo, Unknown }

fn sort(path: &Path) -> Drop {
    if path.is_dir() {
        return if path.join("title.tmd").is_file() { Drop::Package } else if path.join("code/app.xml").is_file() { Drop::Game } else { Drop::Content };
    }
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("rpx") => Drop::Rpx,
        Some("wav" | "btsnd") => Drop::Sound,
        Some("png" | "jpg" | "jpeg" | "bmp" | "webp" | "tga") => match image::image_dimensions(path) {
            Ok((w, h)) if w as f32 / h as f32 >= 2.5 => Drop::Logo,
            Ok((w, h)) if w as f32 / h as f32 >= 1.25 => Drop::Screen,
            Ok(_) => Drop::Icon,
            Err(_) => Drop::Unknown,
        },
        _ => Drop::Unknown,
    }
}

fn folder_size(p: &Path) -> Res<(usize, u64)> {
    let (mut n, mut total) = (0, 0);
    for e in std::fs::read_dir(p).map_err(|_| "Ce dossier n'existe pas ou ne se lit pas.".to_string())?.flatten() {
        let m = std::fs::metadata(e.path()).map_err(|e| e.to_string())?;
        let (a, b) = if m.is_dir() { folder_size(&e.path())? } else { (1, m.len()) };
        n += a;
        total += b;
    }
    Ok((n, total))
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        style(&cc.egui_ctx);
        let mut app = App {
            page: Page::New, form: Form::default(), folder: String::new(), place: String::new(), key: String::new(), show_key: false, accept: false,
            package: String::new(), original: String::new(), filter: String::new(), part: 0, code: Lazy::default(), content: Lazy::default(), sound: Lazy::default(),
            pics: Default::default(), textures: Default::default(), plan: Lazy::default(), plan_icon: None, run: None, results: [None, None, None], closing: false, fresh: false,
        };
        for a in std::env::args_os().skip(1) { app.take(Path::new(&a)); } // déposés sur l'icône du programme
        app
    }

    fn take(&mut self, path: &Path) {
        let kind = sort(path);
        let path = path.display().to_string();
        let f = &mut self.form;
        match kind {
            Drop::Game => { self.set_game(path); self.page = Page::Pack; return; }
            Drop::Package => { self.package = path; self.page = Page::Check; self.results[2] = None; return; }
            Drop::Content if self.page == Page::Check => { self.original = path; return; }
            Drop::Content if self.page == Page::Pack => { self.set_game(path); return; } // l'analyse dira ce qui manque
            Drop::Content => f.content = path,
            Drop::Rpx => f.rpx = path,
            Drop::Sound => f.sound = path,
            Drop::Icon => f.icon = path,
            Drop::Logo => f.logo = path,
            Drop::Screen if f.tv.is_empty() => f.tv = path,
            Drop::Screen => f.gamepad = path,
            Drop::Unknown => { self.results[self.page as usize] = Some(Err(format!("Je ne sais pas quoi faire de ce fichier : {path}"))); return; }
        }
        self.page = Page::New;
    }

    fn set_game(&mut self, folder: String) {
        if self.place.is_empty() { self.place = Path::new(&folder).parent().map(|p| p.display().to_string()).unwrap_or_default(); }
        self.folder = folder;
        self.plan = Lazy::default();
        self.results[1] = None;
    }

    fn start(&mut self, ctx: &egui::Context, work: impl FnOnce(&Job) -> Res<Done> + Send + 'static) {
        let job = Arc::new(Job::default());
        self.results[self.page as usize] = None;
        let now = Instant::now();
        self.run = Some(Run { page: self.page, rx: spawn(ctx, { let job = job.clone(); move || work(&job) }), job, start: now, phase: (0, now) });
    }

    fn finish(&mut self) {
        let Some(run) = &self.run else { return };
        let Ok(result) = run.rx.try_recv() else { return };
        let page = run.page;
        if let Ok(Done::Made(out, _)) = &result {
            let out = out.display().to_string();
            self.set_game(out);
            self.place = clean(&self.form.place);
            self.page = Page::Pack;
        }
        if let Ok(Done::Packed(out, ..)) = &result {
            self.package = out.display().to_string();
            self.original = clean(&self.folder);
        }
        // Le dossier vient d'être fait : on le dit sur la page où il s'affiche maintenant.
        let page = if matches!(result, Ok(Done::Made(..))) { Page::Pack } else { page };
        self.fresh = true;
        self.results[page as usize] = Some(result);
        self.run = None;
    }

    // ------------------------------------------------------------ 1. nouveau jeu

    fn look_at_form(&mut self, ctx: &egui::Context) {
        let f = &self.form;
        self.code.poll(ctx, &clean(&f.rpx), |p| newgame::code_size(Path::new(p)));
        self.content.poll(ctx, &clean(&f.content), |p| folder_size(Path::new(p)));
        self.sound.poll(ctx, &clean(&f.sound), |p| {
            let d = newgame::sound(Some(Path::new(p)))?;
            Ok(d.get(4..8).map_or(0.0, |b| u32::from_be_bytes(b.try_into().unwrap()) as f32 / 48000.0))
        });
        let gamepad = if clean(&f.gamepad).is_empty() { &f.tv } else { &f.gamepad };
        for (i, (kind, path)) in [(Pic::Icon, &f.icon), (Pic::Tv, &f.tv), (Pic::Gamepad, gamepad), (Pic::Logo, &f.logo)].into_iter().enumerate() {
            self.pics[i].poll(ctx, &clean(path), move |p| {
                let im = kind.render(Some(Path::new(p)))?;
                Ok(egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw()))
            });
            let lazy = &self.pics[i];
            match lazy.ok() {
                Some(im) if self.textures[i].as_ref().map(|t| &t.0) != Some(&lazy.input) => {
                    self.textures[i] = Some((lazy.input.clone(), ctx.load_texture(format!("pic{i}"), im.clone(), Default::default())));
                }
                None if lazy.rx.is_none() => self.textures[i] = None,
                _ => {}
            }
        }
    }

    fn page_new(&mut self, ui: &mut Ui) {
        self.look_at_form(ui.ctx());
        let wide = ui.available_width() > 820.0;
        let right = if wide { 300.0 } else { 0.0 };
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - right - if wide { 12.0 } else { 0.0 });
                self.form_cards(ui);
            });
            if wide { ui.vertical(|ui| { ui.set_width(ui.available_width()); self.preview(ui); }); }
        });
    }

    fn form_cards(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let id = newgame::title_id_of(&self.form.name, Some(&self.form.id));
        let id_text = match &id {
            Ok(_) if self.form.name.trim().is_empty() && self.form.id.trim().is_empty() => "Vide : fait à partir du nom. Le même nom donne toujours le même numéro.".into(),
            Ok(t) => format!("Sera {}", dashed(u64::from_str_radix(t, 16).unwrap())),
            Err(e) => e.clone(),
        };
        let f = &mut self.form;
        card(ui, |ui| {
            field(ui, "Nom *", &mut f.name, Pick::None, "", None);
            field(ui, "Créateur", &mut f.by, Pick::None, "Vide : Homebrew", None);
            field(ui, "Title ID", &mut f.id, Pick::None, &id_text, id.as_ref().err().map(String::as_str));
        });
        card(ui, |ui| {
            let code = self.code.ok().map(|n| format!("Programme Wii U, {} de code", size(*n)));
            field(ui, "Programme *", &mut f.rpx, Pick::File("Programme Wii U", &["rpx"]), code.as_deref().unwrap_or("Le fichier .rpx du jeu"), self.code.err());
            let files = self.content.ok().map(|(n, s)| format!("{}, {}", count(*n, "fichier"), size(*s)));
            field(ui, "Fichiers du jeu", &mut f.content, Pick::Folder, files.as_deref().unwrap_or("Ce que le jeu lit dans /vol/content/. Peut rester vide."), self.content.err());
        });
        card(ui, |ui| {
            field(ui, "Icône", &mut f.icon, PICTURE, "Carrée, 128 x 128 ou plus", self.pics[0].err());
            field(ui, "Image TV", &mut f.tv, PICTURE, "1280 x 720, pendant le démarrage", self.pics[1].err());
            let bad = if clean(&f.gamepad).is_empty() { None } else { self.pics[2].err() };
            field(ui, "Image GamePad", &mut f.gamepad, PICTURE, "Vide : l'image TV", bad);
            field(ui, "Logo", &mut f.logo, PICTURE, "Petit, 170 x 42, fond transparent", self.pics[3].err());
            let sound = self.sound.ok().map(|s| format!("{s:.1} secondes").replace('.', ","));
            field(ui, "Son", &mut f.sound, Pick::File("Son", &["wav", "btsnd"]), sound.as_deref().unwrap_or("WAV 48000 Hz, stéréo, 16 bits. Les 6 premières secondes."), self.sound.err());
        });
        let mut go = None;
        card(ui, |ui| {
            let out = some(&f.place).filter(|_| !f.name.trim().is_empty()).map(|d| Path::new(&d).join(safe_name(&f.name)).display().to_string());
            field(ui, "Où le mettre *", &mut f.place, Pick::Folder, out.as_deref().unwrap_or("Un dossier au nom du jeu sera créé dedans."), None);
            let mut missing = vec![];
            if f.name.trim().is_empty() { missing.push("le nom"); }
            if self.code.ok().is_none() { missing.push("le programme"); }
            if out.is_none() && !missing.contains(&"le nom") { missing.push("où le mettre"); }
            if id.is_err() { missing.push("un title ID correct"); }
            ui.horizontal(|ui| {
                ui.add_space(LABEL + 8.0);
                if primary(ui, "Créer le dossier", missing.is_empty() && self.run.is_none()) {
                    let path = |s: &str| some(s).map(PathBuf::from);
                    let game = NewGame { name: f.name.clone(), publisher: f.by.clone(), rpx: clean(&f.rpx).into(), content: path(&f.content), icon: path(&f.icon), tv: path(&f.tv),
                        gamepad: path(&f.gamepad), logo: path(&f.logo), sound: path(&f.sound), title_id: some(&f.id) };
                    go = out.clone().map(|o| (game, PathBuf::from(o)));
                }
                if !missing.is_empty() { small(ui, format!("Il manque {}", missing.join(", ")), p.muted); }
            });
        });
        if let Some((game, out)) = go { self.start(ui.ctx(), move |_| game.make(&out).map(|t| Done::Made(out, t))); }
        self.result(ui, Page::New);
    }

    fn preview(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        card(ui, |ui| {
            let w = ui.available_width();
            let show = |ui: &mut Ui, i: usize, size: egui::Vec2, round: f32| {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                let color = Color32::from_rgb(24, 26, 38);
                ui.painter().rect_filled(r, round, color);
                if let Some((_, t)) = &self.textures[i] {
                    egui::Image::new((t.id(), size)).rounding(round).paint_at(ui, r);
                }
            };
            ui.horizontal(|ui| {
                show(ui, 0, vec2(80.0, 80.0), 14.0);
                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    let name = self.form.name.trim();
                    ui.add(egui::Label::new(strong(if name.is_empty() { "Nom du jeu" } else { name }, 17.0)).wrap());
                    small(ui, some(&self.form.by).unwrap_or("Homebrew".into()), p.muted);
                });
            });
            ui.add_space(10.0);
            for (i, title, ratio, width) in [(1, "Télé", 720.0 / 1280.0, 1.0), (2, "GamePad", 480.0 / 854.0, 0.72), (3, "Logo", 42.0 / 170.0, 0.72)] {
                small(ui, title, p.muted);
                show(ui, i, vec2(w * width, w * width * ratio), 4.0);
                ui.add_space(6.0);
            }
            small(ui, "Exactement ce que la console affichera.", p.muted);
        });
    }

    // ------------------------------------------------------------ 2. emballer

    fn key_field(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            let l = ui.allocate_ui_with_layout(vec2(LABEL, 30.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(LABEL); ui.label("Common key *") }).inner;
            ui.add(egui::TextEdit::singleline(&mut self.key).password(!self.show_key).desired_width(ui.available_width() - 194.0).margin(Margin::symmetric(8.0, 6.0))).labelled_by(l.id);
            if ui.add_sized([80.0, 30.0], egui::Button::new(if self.show_key { "Cacher" } else { "Montrer" })).clicked() { self.show_key ^= true; }
            if ui.add_sized([80.0, 30.0], egui::Button::new("Fichier")).on_hover_text("Lire la clé dans un fichier texte").clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_file() {
                    match std::fs::read_to_string(&f) {
                        Ok(t) if t.len() < 200 => self.key = t.trim().into(),
                        _ => self.results[self.page as usize] = Some(Err("Ce fichier ne contient pas une common key en texte.".into())),
                    }
                }
            }
        });
        let n = self.key.chars().filter(|c| !c.is_whitespace()).count();
        match pack::key_of(&self.key) {
            Ok(_) => under(ui, "32 caractères. Elle n'est jamais enregistrée.", p.good),
            Err(_) if n == 0 => under(ui, "Celle de ta Wii U, 32 caractères. Elle n'est jamais enregistrée.", p.muted),
            Err(_) => under(ui, &format!("Il faut 32 caractères, 0-9 et A-F ({n} pour l'instant)."), p.bad),
        }
    }

    fn page_pack(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let before = self.folder.clone();
        self.plan.poll(ui.ctx(), &clean(&self.folder), |f| Plan::new(Path::new(f)));
        self.result(ui, Page::Pack);
        card(ui, |ui| {
            let ok = self.plan.ok().map(|n| format!("{}, {}, {}", count(n.file_count(), "fichier"), size(n.total()), count(n.parts.len(), "partie")));
            let hint = if self.plan.rx.is_some() { "Lecture du dossier..." } else { ok.as_deref().unwrap_or("Avec code, content et meta dedans") };
            field(ui, "Dossier du jeu *", &mut self.folder, Pick::Folder, hint, self.plan.err());
            let out = self.out();
            field(ui, "Où le mettre *", &mut self.place, Pick::Folder, &out.as_ref().map_or("Par exemple le dossier install de ta carte SD".into(), |o| o.display().to_string()), None);
            self.key_field(ui);
            let danger = self.plan.ok().and_then(|n| warning(n.info.title_id));
            if let Some(w) = &danger {
                under(ui, w, p.warn);
                ui.horizontal(|ui| { ui.add_space(LABEL + 8.0); ui.checkbox(&mut self.accept, "Emballer quand même"); });
            }
            let mut missing = vec![];
            if self.plan.ok().is_none() { missing.push("un dossier de jeu correct"); }
            if clean(&self.place).is_empty() { missing.push("où le mettre"); }
            let key = pack::key_of(&self.key);
            if key.is_err() { missing.push("la common key"); }
            if danger.is_some() && !self.accept { missing.push("ton accord sur le title ID"); }
            ui.horizontal(|ui| {
                ui.add_space(LABEL + 8.0);
                if primary(ui, "Emballer", missing.is_empty() && self.run.is_none()) {
                    let (folder, out, key) = (PathBuf::from(clean(&self.folder)), out.unwrap(), key.unwrap());
                    self.start(ui.ctx(), move |job| {
                        let t = Instant::now();
                        pack::pack(&folder, &out, &key, None, job).map(|(size, files)| Done::Packed(out, size, files, t.elapsed()))
                    });
                }
                if ui.add_enabled(self.plan.value.is_some(), egui::Button::new("Relire le dossier").min_size(vec2(0.0, 38.0))).clicked() { self.plan = Lazy::default(); self.plan_icon = None; }
                if !missing.is_empty() { small(ui, format!("Il manque {}", missing.join(", ")), p.muted); }
            });
        });
        if self.folder != before { self.accept = false; self.results[1] = None; }
        self.contents(ui);
    }

    fn out(&self) -> Option<PathBuf> {
        let folder = clean(&self.folder);
        Some(Path::new(&some(&self.place)?).join(format!("{} [package]", safe_name(&Path::new(&folder).file_name()?.to_string_lossy()))))
    }

    /// Ce qu'il y aura dans le paquet : ses parties, et les fichiers de celle qu'on choisit.
    fn contents(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let Some(plan) = self.plan.ok() else { return };
        if self.plan_icon.as_ref().map(|i| &i.0) != Some(&self.plan.input) {
            let t = Pic::Icon.render(Some(&plan.folder.join("meta/iconTex.tga"))).ok().map(|im| {
                ui.ctx().load_texture("plan", egui::ColorImage::from_rgba_unmultiplied([128, 128], im.as_raw()), Default::default())
            });
            self.plan_icon = Some((self.plan.input.clone(), t));
            // Montrer d'abord la plus grosse partie : c'est là que sont les fichiers du jeu.
            self.part = (0..plan.parts.len()).max_by_key(|&i| plan.parts[i].used).unwrap_or(0);
        }
        let icon = self.plan_icon.as_ref().and_then(|i| i.1.as_ref());
        self.part = self.part.min(plan.parts.len() - 1);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = icon { ui.add(egui::Image::new((t.id(), vec2(56.0, 56.0))).rounding(10.0)); }
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(strong(&plan.name, 18.0)).truncate());
                    small(ui, format!("{}, version {}", dashed(plan.info.title_id), plan.info.version), p.muted);
                });
            });
            ui.add_space(8.0);
            let biggest = plan.parts.iter().map(|x| x.used).max().unwrap_or(1).max(1);
            let height = (plan.parts.len() as f32 * 30.0).clamp(270.0, 540.0);
            ui.horizontal_top(|ui| {
                let left = (ui.available_width() * 0.46).max(300.0);
                ui.vertical(|ui| {
                    ui.set_width(left);
                    ScrollArea::vertical().id_salt("parts").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, x) in plan.parts.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 30.0), Sense::click());
                            let what = match x.files.len() { 0 if i == 0 => "Liste des fichiers".into(), 0 => "Vide".into(), 1 => plan.entries[x.files[0]].rel.clone(), n => count(n, "fichier") };
                            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, self.part == i, format!("Partie {i:02X}, {what}")));
                            if resp.clicked() { self.part = i; }
                            if self.part == i { ui.painter().rect_filled(r, 5.0, p.accent.gamma_multiply(0.16)); }
                            else if resp.hovered() { ui.painter().rect_filled(r, 5.0, p.input); }
                            if resp.has_focus() { ui.painter().rect_stroke(r, 5.0, Stroke::new(1.5_f32, p.accent)); }
                            let paint = ui.painter().with_clip_rect(r);
                            let y = r.center().y;
                            paint.text(egui::pos2(r.min.x + 8.0, y), Align2::LEFT_CENTER, format!("{i:02X}"), FontId::monospace(13.0), p.muted);
                            let bar = egui::Rect::from_min_size(egui::pos2(r.max.x - 150.0, y - 3.0), vec2(64.0, 6.0));
                            paint.rect_filled(bar, 3.0, p.line);
                            if x.used > 0 { paint.rect_filled(bar.with_max_x(bar.min.x + (64.0 * x.used as f32 / biggest as f32).max(3.0)), 3.0, p.accent); }
                            if i > 0 { paint.text(egui::pos2(r.max.x - 8.0, y), Align2::RIGHT_CENTER, size(x.used), FontId::proportional(13.0), p.ink); }
                            let names = egui::Rect::from_min_max(egui::pos2(r.min.x + 38.0, r.min.y), egui::pos2(bar.min.x - 8.0, r.max.y));
                            paint.with_clip_rect(names).text(egui::pos2(names.min.x, y), Align2::LEFT_CENTER, what, FontId::proportional(14.0), p.ink);
                        }
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    let x = &plan.parts[self.part];
                    if self.part == 0 { small(ui, "La partie 00 dit à la console où se trouve chaque fichier. Choisis une autre partie pour voir ce qu'elle contient.", p.muted); return; }
                    small(ui, if x.hashed() { "Partie avec une empreinte par bloc de 64 Ko" } else { "Partie simple, une seule empreinte" }, p.muted);
                    file_rows(ui, "files", height - 24.0, x.files.len(), |i| { let e = &plan.entries[x.files[i]]; (&e.rel, e.size) });
                });
            });
        });
    }

    // ------------------------------------------------------------ 3. vérifier

    fn page_check(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        card(ui, |ui| {
            let there = clean(&self.package).is_empty() || Path::new(&clean(&self.package)).join("title.tmd").is_file();
            field(ui, "Paquet *", &mut self.package, Pick::Folder, "Le dossier avec title.tmd et les fichiers .app", (!there).then_some("Il n'y a pas de title.tmd dans ce dossier."));
            field(ui, "Dossier du jeu", &mut self.original, Pick::Folder, "Pour comparer chaque fichier à l'original. Vide : contrôle des empreintes seulement.", None);
            self.key_field(ui);
            let key = pack::key_of(&self.key);
            let mut missing = vec![];
            if !there || clean(&self.package).is_empty() { missing.push("un paquet"); }
            if key.is_err() { missing.push("la common key"); }
            ui.horizontal(|ui| {
                ui.add_space(LABEL + 8.0);
                if primary(ui, "Vérifier", missing.is_empty() && self.run.is_none()) {
                    let (package, original, key) = (PathBuf::from(clean(&self.package)), some(&self.original).map(PathBuf::from), key.unwrap());
                    self.filter.clear();
                    self.start(ui.ctx(), move |job| pack::check(&package, original.as_deref(), &key, job).map(Done::Checked));
                }
                if !missing.is_empty() { small(ui, format!("Il manque {}", missing.join(", ")), p.muted); }
            });
        });
        self.result(ui, Page::Check);
        if let Some(Ok(Done::Checked(r))) = &self.results[2] {
            card(ui, |ui| {
                field(ui, "Chercher", &mut self.filter, Pick::None, "", None);
                let want = self.filter.to_lowercase();
                let list: Vec<_> = r.list.iter().filter(|f| want.is_empty() || f.0.to_lowercase().contains(&want)).collect();
                if list.is_empty() { small(ui, "Aucun fichier avec ce nom.", p.muted); }
                file_rows(ui, "checked", ui.available_height().max(260.0), list.len(), |i| (&list[i].0, list[i].1));
            });
        }
    }

    // ------------------------------------------------------------ résultats et avancement

    fn result(&mut self, ui: &mut Ui, page: Page) {
        let p = pal(ui);
        let (mut close, top) = (false, ui.cursor().min);
        match &self.results[page as usize] {
            None => return,
            Some(Err(e)) => notice(ui, p.bad, if e == "Arrêté." { "Arrêté" } else { "Ça n'a pas marché" }, if e == "Arrêté." { "Rien n'a été gardé." } else { e }, |ui| close = ui.button("Fermer").clicked()),
            Some(Ok(Done::Made(out, t))) => notice(ui, p.good, "Le dossier du jeu est prêt", &format!("Title ID {}. Tu peux encore changer des choses dedans, puis l'emballer ici.", dashed(*t)), |ui| {
                ui.horizontal(|ui| { if ui.button("Ouvrir le dossier").clicked() { reveal(out); } close = ui.button("Fermer").clicked(); });
            }),
            Some(Ok(Done::Packed(out, bytes, files, time))) => notice(ui, p.good, "Paquet fait et vérifié",
                &format!("{}, {} en {} s.\nCopie ce dossier dans sd:/install/ puis installe-le avec WUP Installer GX2 :\n{}", count(*files, "fichier"), size(*bytes), format!("{:.1}", time.as_secs_f32()).replace('.', ","), out.display()), |ui| {
                ui.horizontal(|ui| { if ui.button("Ouvrir le paquet").clicked() { reveal(out); } close = ui.button("Fermer").clicked(); });
            }),
            Some(Ok(Done::Checked(r))) => notice(ui, p.good, "Le paquet est bon",
                &format!("{}, version {}. {}, {}, {}.", dashed(r.title_id), r.version, count(r.files, "fichier"), count(r.parts, "partie"), size(r.size)), |_| {}),
        }
        if std::mem::take(&mut self.fresh) { ui.scroll_to_rect(egui::Rect::from_min_max(top, ui.min_rect().max), None); }
        if close { self.results[page as usize] = None; }
    }

    fn progress(&mut self, ctx: &egui::Context) {
        let Some(run) = &mut self.run else { return };
        ctx.request_repaint_after(Duration::from_millis(60));
        let phase = run.job.phase.load(Relaxed);
        if phase != run.phase.0 { run.phase = (phase, Instant::now()); }
        egui::TopBottomPanel::bottom("progress").frame(Frame::none().fill(ctx.style().visuals.window_fill).inner_margin(Margin::symmetric(24.0, 14.0))).show(ctx, |ui| {
            let p = pal(ui);
            let stopping = run.job.cancel.load(Relaxed);
            ui.horizontal(|ui| {
                let what = match (run.page, phase) {
                    _ if stopping => "Arrêt en cours",
                    (Page::New, _) => "Création du dossier",
                    (Page::Pack, 1) => "Étape 1 sur 2 : chiffrement",
                    (Page::Pack, 2) => "Étape 2 sur 2 : relecture et comparaison",
                    (Page::Check, 2) => "Relecture du paquet",
                    _ => "Préparation",
                };
                ui.label(strong(what, 14.0));
                let (done, total, t) = (run.job.done.load(Relaxed), run.job.total.load(Relaxed), run.phase.1.elapsed().as_secs_f64());
                if phase > 0 && t > 0.5 && done > 0 {
                    let speed = done as f64 / t;
                    let left = (total.saturating_sub(done) as f64 / speed).ceil() as u64;
                    let left = if left >= 60 { format!("{} min {:02} s", left / 60, left % 60) } else { format!("{left} s") };
                    small(ui, format!("{} sur {}, {}/s, encore {left} pour cette étape", size(done.min(total)), size(total), size(speed as u64)), p.muted);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if run.page != Page::New && ui.add_enabled(!stopping, egui::Button::new("Arrêter")).clicked() { run.job.cancel.store(true, Relaxed); }
                    small(ui, format!("{} s", run.start.elapsed().as_secs()), p.muted);
                });
            });
            let bar = egui::ProgressBar::new(if phase == 0 { 0.0 } else { run.job.fraction() }).fill(p.accent).desired_height(8.0);
            ui.add(if phase == 0 { bar.animate(true) } else { bar });
        });
    }

    fn rail(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("rail").exact_width(188.0).resizable(false).show_separator_line(false).frame(Frame::none().fill(ctx.style().visuals.window_fill).inner_margin(Margin::symmetric(12.0, 20.0))).show(ctx, |ui| {
            let p = pal(ui);
            ui.horizontal(|ui| { ui.add_space(8.0); ui.label(strong("NUS Packer", 20.0)); });
            ui.add_space(18.0);
            for (page, t) in [(Page::New, "Nouveau jeu"), (Page::Pack, "Emballer"), (Page::Check, "Vérifier")] {
                let on = self.page == page;
                let text = if on { strong(t, 15.0).color(p.accent) } else { RichText::new(t).size(15.0) };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, t));
                if on { ui.painter().rect_filled(r, 8.0, p.accent.gamma_multiply(0.14)); } else if resp.hovered() { ui.painter().rect_filled(r, 8.0, p.input); }
                if resp.has_focus() { ui.painter().rect_stroke(r, 8.0, Stroke::new(1.5_f32, p.accent)); }
                let g = egui::WidgetText::from(text).into_galley(ui, None, f32::INFINITY, TextStyle::Body);
                ui.painter().galley(egui::pos2(r.min.x + 12.0, r.center().y - g.size().y / 2.0), g, p.ink);
                if resp.clicked() { self.page = page; }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                let dark = ui.visuals().dark_mode;
                if ui.add_sized([ui.available_width(), 32.0], egui::Button::new(if dark { "Thème clair" } else { "Thème sombre" })).clicked() {
                    ctx.set_theme(if dark { egui::Theme::Light } else { egui::Theme::Dark });
                }
                ui.add_space(8.0);
                small(ui, "Pour tes propres jeux et homebrews. La console doit avoir un custom firmware, comme Aroma.", p.muted);
            });
        });
    }

    fn close_and_drop(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.run.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }
        if self.closing {
            let Some(run) = &self.run else { ctx.send_viewport_cmd(egui::ViewportCommand::Close); return };
            let can_stop = run.page != Page::New;
            let mut stay = false;
            egui::Window::new("Un travail est en cours").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
                ui.label(if can_stop { "La fenêtre se fermera quand ce sera fini. Si tu arrêtes maintenant, le paquet commencé est supprimé." } else { "La fenêtre se fermera quand le dossier sera fait." });
                ui.horizontal(|ui| {
                    if can_stop && ui.button("Arrêter et fermer").clicked() { run.job.cancel.store(true, Relaxed); }
                    stay = ui.button("Garder ouvert").clicked();
                });
            });
            if stay { self.closing = false; }
        }
        for f in ctx.input(|i| i.raw.dropped_files.clone()) { if let Some(path) = f.path { self.take(&path); } }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = if ctx.style().visuals.dark_mode { DARK } else { LIGHT };
            let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            let r = ctx.screen_rect();
            paint.rect_filled(r, 0.0, p.back.gamma_multiply(0.92));
            paint.rect_stroke(r.shrink(16.0), 12.0, Stroke::new(2.0_f32, p.accent));
            paint.text(r.center(), Align2::CENTER_CENTER, "Lâche ici, chaque fichier va dans la bonne case", FontId::new(22.0, semi()), p.ink);
        }
    }
}

/// Une longue liste de fichiers. Seules les lignes visibles sont dessinées.
fn file_rows<'a>(ui: &mut Ui, id: &str, height: f32, n: usize, get: impl Fn(usize) -> (&'a String, u64)) {
    let p = pal(ui);
    ScrollArea::vertical().id_salt(id).max_height(height).auto_shrink([false, true]).show_rows(ui, 20.0, n, |ui, rows| {
        for i in rows {
            let (name, bytes) = get(i);
            ui.allocate_ui_with_layout(vec2(ui.available_width() - 8.0, 20.0), Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_size(vec2(ui.available_width(), 20.0));
                ui.label(RichText::new(size(bytes)).small().color(p.muted));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(name).truncate()));
            });
        }
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.finish();
        self.rail(ctx);
        self.progress(ctx);
        egui::CentralPanel::default().frame(Frame::none().fill(ctx.style().visuals.panel_fill).inner_margin(Margin { left: 24.0, right: 12.0, top: 18.0, bottom: 12.0 })).show(ctx, |ui| {
            ScrollArea::vertical().id_salt(self.page as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width() - 14.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                let (title, sub) = match self.page {
                    Page::New => ("Nouveau jeu", "Fabrique le dossier du jeu à partir de son programme. Tu peux déposer tous tes fichiers d'un coup sur la fenêtre."),
                    Page::Pack => ("Emballer", "Transforme le dossier du jeu en paquet installable, puis le relit pour le comparer à tes fichiers."),
                    Page::Check => ("Vérifier", "Relit un paquet comme le fait la console et contrôle chaque empreinte."),
                };
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.heading(title);
                    ui.add(egui::Label::new(RichText::new(sub).color(pal(ui).muted)).wrap());
                });
                ui.scope(|ui| match self.page { Page::New => self.page_new(ui), Page::Pack => self.page_pack(ui), Page::Check => self.page_check(ui) });
            });
        });
        self.close_and_drop(ctx);
    }
}

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("icône");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1120.0, 800.0]).with_min_inner_size([760.0, 520.0]).with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("NUS Packer", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

#[test]
fn dropped_files_go_to_the_right_place() {
    let t = tempfile::tempdir().unwrap();
    let j = |p: &str| t.path().join(p);
    for d in ["game/code", "package", "files"] { std::fs::create_dir_all(j(d)).unwrap(); }
    for f in ["game/code/app.xml", "package/title.tmd", "a.RPX", "s.wav", "x.txt", "broken.png"] { std::fs::write(j(f), "").unwrap(); }
    for (n, w, h) in [("icon.png", 64, 64), ("tv.png", 64, 36), ("logo.png", 170, 42)] { image::RgbaImage::new(w, h).save(j(n)).unwrap(); }
    for (n, want) in [("game", Drop::Game), ("package", Drop::Package), ("files", Drop::Content), ("a.RPX", Drop::Rpx), ("s.wav", Drop::Sound), ("x.txt", Drop::Unknown),
        ("broken.png", Drop::Unknown), ("icon.png", Drop::Icon), ("tv.png", Drop::Screen), ("logo.png", Drop::Logo)] { assert_eq!(sort(&j(n)), want, "{n}"); }
}
