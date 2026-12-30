//! Fabrique le dossier d'un jeu (code/, content/, meta/) à partir d'un programme (.rpx), de ses fichiers et d'images.
use crate::pack::{inside, must_be_free};
use crate::{at, Res};
use image::{imageops, Rgba, RgbaImage};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const LANGUAGES: [&str; 12] = ["ja", "en", "fr", "de", "it", "es", "zhs", "ko", "nl", "pt", "ru", "zht"];
const MOVIE: &[u8] = include_bytes!("../assets/bootMovie.h264");
const DARK: Rgba<u8> = Rgba([24, 26, 38, 255]);

/// Tout ce qu'il faut pour un nouveau jeu. Seuls le nom et le programme sont obligatoires.
#[derive(Default, Clone)]
pub struct NewGame {
    pub name: String,
    pub publisher: String,
    pub rpx: PathBuf,
    pub content: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub tv: Option<PathBuf>,
    pub gamepad: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub sound: Option<PathBuf>,
    pub title_id: Option<String>,
}

// ---------------------------------------------------------------- les trois XML

struct Xml(String, &'static str);

impl Xml {
    fn new(kind: &'static str) -> Self { Xml(format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{kind} type=\"complex\" access=\"777\">\n"), kind) }
    fn row(&mut self, name: &str, kind: &str, length: usize, v: &str) {
        let v = v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        writeln!(self.0, "  <{name} type=\"{kind}\" length=\"{length}\">{v}</{name}>").unwrap();
    }
    fn num(&mut self, name: &str, v: u32) { self.row(name, "unsignedInt", 4, &v.to_string()); }
    fn hex(&mut self, name: &str, v: &str, length: usize) { self.row(name, "hexBinary", length, &format!("{v:0>w$}", w = length * 2)); }
    fn text(&mut self, name: &str, length: usize, v: &str) { self.row(name, "string", length, v); }
    fn end(mut self) -> String { writeln!(self.0, "</{}>", self.1).unwrap(); self.0 }
}

fn app_xml(title_id: &str, group: &str) -> String {
    let mut x = Xml::new("app");
    x.num("version", 1);
    x.hex("os_version", "000500101000400A", 8);
    x.hex("title_id", title_id, 8);
    x.hex("title_version", "", 2);
    x.num("sdk_version", 20811);
    x.hex("app_type", "80000000", 4);
    x.hex("group_id", group, 4);
    x.hex("os_mask", "", 32);
    x.end()
}

fn cos_xml(program: &str, code: u32) -> String {
    let mut x = Xml::new("app");
    x.num("version", 1);
    x.num("cmdFlags", 0);
    x.text("argstr", 4096, program);
    x.hex("avail_size", "", 4);
    x.hex("codegen_size", "", 4);
    x.hex("codegen_core", "1", 4);
    x.hex("max_size", "40000000", 4);
    x.hex("max_codesize", &format!("{code:08X}"), 4);
    // BSP, DK, USB classes, UHS, FS, MCP, NIM, ACT, FPD, BOSS, ACP, PDM, AC, NDM, NSEC
    x.0.push_str("  <permissions type=\"complex\">\n");
    for (i, g) in [1, 3, 9, 12, 11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22].iter().enumerate() {
        writeln!(x.0, "    <p{i} type=\"complex\">\n      <group type=\"unsignedInt\" length=\"4\">{g}</group>\n      \
            <mask type=\"hexBinary\" length=\"8\">FFFFFFFFFFFFFFFF</mask>\n    </p{i}>").unwrap();
    }
    x.0.push_str("  </permissions>\n");
    for w in ["stack", "redzone"] { for i in 0..3 { x.hex(&format!("default_{w}{i}_size"), "", 4); } }
    for i in 0..3 { x.hex(&format!("exception_stack{i}_size"), "1000", 4); }
    x.end()
}

fn meta_xml(title_id: &str, group: &str, code: &str, name: &str, publisher: &str) -> String {
    let mut x = Xml::new("menu");
    x.num("version", 1);
    x.text("product_code", 32, &format!("WUP-N-{code}"));
    x.text("content_platform", 32, "WUP");
    x.text("company_code", 8, "0001");
    x.text("mastering_date", 32, "");
    x.num("logo_type", 0);
    for n in ["app_launch_type", "invisible_flag", "no_managed_flag", "no_event_log", "no_icon_database"] { x.hex(n, "", 4); }
    x.hex("launching_flag", "4", 4);
    x.hex("install_flag", "", 4);
    x.num("closing_msg", 1);
    x.num("title_version", 0);
    x.hex("title_id", title_id, 8);
    x.hex("group_id", group, 4);
    x.hex("boss_id", "", 8);
    x.hex("os_version", "000500101000400A", 8);
    x.hex("app_size", "", 8);
    x.hex("common_save_size", "1790000", 8);
    for n in ["account_save_size", "common_boss_size", "account_boss_size"] { x.hex(n, "", 8); }
    x.num("save_no_rollback", 0);
    x.hex("join_game_id", "", 4);
    x.hex("join_game_mode_mask", "", 8);
    x.num("bg_daemon_enable", 1);
    for n in ["olv_accesskey", "wood_tin", "e_manual", "e_manual_version"] { x.num(n, 0); }
    x.hex("region", "FFFFFFFF", 4);
    for n in ["cero", "esrb", "bbfc", "usk", "pegi_gen", "pegi_fin", "pegi_prt", "pegi_bbfc", "cob", "grb", "cgsrr", "oflc", "reserved0", "reserved1", "reserved2", "reserved3"] {
        x.num(&format!("pc_{n}"), if n == "bbfc" || n == "pegi_fin" || n.starts_with("reserved") { 192 } else { 128 });
    }
    for (n, v) in [("nunchaku", 1), ("classic", 1), ("urcc", 1), ("board", 0), ("usb_keyboard", 1), ("etc", 0)] { x.num(&format!("ext_dev_{n}"), v); }
    x.text("ext_dev_etc_name", 512, "");
    for (n, v) in [("eula_version", 0), ("drc_use", 1), ("network_use", 1), ("online_account_use", 0), ("direct_boot", 0)] { x.num(n, v); }
    for i in 0..8 { x.hex(&format!("reserved_flag{i}"), match i { 0 => "10001", 6 => "3", _ => "" }, 4); }
    for (tag, length, v) in [("longname", 512, name), ("shortname", 256, name), ("publisher", 256, publisher)] {
        for l in LANGUAGES { x.text(&format!("{tag}_{l}"), length, v); }
    }
    for i in 0..32 { x.hex(&format!("add_on_unique_id{i}"), "", 4); }
    x.end()
}

// ---------------------------------------------------------------- programme et title ID

/// Place que prend le programme dans la mémoire de code de la console (ses sections sont compressées dans le fichier).
pub fn code_size(path: &Path) -> Res<u64> {
    let d = at(fs::read(path), path)?;
    let bad = || format!("Ce n'est pas un programme Wii U (.rpx) : {}", path.display());
    let be = |pos: usize, n: usize| d.get(pos..pos.checked_add(n)?).map(|b| b.iter().fold(0usize, |a, &c| a << 8 | c as usize));
    if d.len() < 0x34 || !d.starts_with(b"\x7fELF\x01\x02") || d[7..9] != [0xCA, 0xFE] { return Err(bad()); }
    let sections = || -> Option<u64> {
        let (table, each, many) = (be(0x20, 4)?, be(0x2E, 2)?, be(0x30, 2)?);
        let mut total = 0;
        for i in 0..many {
            let s = table + i * each + 8;
            let (flags, pos, size) = (be(s, 4)?, be(s + 8, 4)?, be(s + 12, 4)?);
            if flags & 4 != 0 { total += if flags & 0x0800_0000 != 0 { be(pos, 4)? } else { size } as u64; } // 4 : du code, 0x08000000 : compressé
        }
        Some(total)
    };
    sections().ok_or_else(bad)
}

/// Title ID fait à partir du nom, dans une plage qu'aucun jeu de l'eShop n'utilise.
pub fn own_id(name: &str) -> String {
    let h = Sha256::digest(name.trim().as_bytes());
    format!("0005000010{:06X}", 0x40_0000 + u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 0xBF_0000)
}

/// Le title ID demandé, ou celui du nom.
pub fn title_id_of(name: &str, wanted: Option<&str>) -> Res<String> {
    let Some(w) = wanted.filter(|w| !w.trim().is_empty()) else { return Ok(own_id(name)) };
    let t: String = w.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_uppercase();
    if t.len() != 16 || !t.starts_with("00050000") || !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Un title ID ressemble à 00050000-1xxxxxxx.".into());
    }
    Ok(t)
}

// ---------------------------------------------------------------- images et son

#[derive(Clone, Copy, PartialEq)]
pub enum Pic { Icon, Tv, Gamepad, Logo }

impl Pic {
    pub fn size(self) -> (u32, u32) {
        match self { Pic::Icon => (128, 128), Pic::Tv => (1280, 720), Pic::Gamepad => (854, 480), Pic::Logo => (170, 42) }
    }
    fn file(self) -> &'static str {
        match self { Pic::Icon => "iconTex.tga", Pic::Tv => "bootTvTex.tga", Pic::Gamepad => "bootDrcTex.tga", Pic::Logo => "bootLogoTex.tga" }
    }
    fn alpha(self) -> bool { matches!(self, Pic::Icon | Pic::Logo) }

    /// L'image telle qu'elle sera sur la console.
    pub fn render(self, path: Option<&Path>) -> Res<RgbaImage> {
        let (w, h) = self.size();
        let mut im = RgbaImage::from_pixel(w, h, if self == Pic::Logo { Rgba([0; 4]) } else { DARK });
        let Some(path) = path else { return Ok(im) };
        let reader = at(at(image::ImageReader::open(path), path)?.with_guessed_format(), path)?;
        let mut p = reader.decode().map_err(|e| format!("Image illisible : {} ({e})", path.display()))?.into_rgba8();
        // Couleurs multipliées par la transparence pendant la mise à l'échelle, sinon les bords bavent.
        for c in p.pixels_mut() { for i in 0..3 { c[i] = ((c[i] as u32 * c[3] as u32 + 127) / 255) as u8; } }
        let (pw, ph) = (p.width() as f64, p.height() as f64);
        let logo = self == Pic::Logo;
        // Le logo tient en entier, à gauche. Les autres remplissent tout, et ce qui dépasse est coupé.
        let k = if logo { ((w - 4) as f64 / pw).min((h - 4) as f64 / ph) } else { (w as f64 / pw).max(h as f64 / ph) };
        let side = |v: f64, least: u32| ((v * k).round_ties_even() as u32).max(least);
        // Une image très étirée ne doit pas remplir la mémoire : couper d'abord ce qui dépassera de loin.
        if !logo && (pw * k).max(ph * k) > 8192.0 {
            let (cw, ch) = (((w as f64 / k).ceil() as u32).clamp(1, p.width()), ((h as f64 / k).ceil() as u32).clamp(1, p.height()));
            p = imageops::crop_imm(&p, (p.width() - cw) / 2, (p.height() - ch) / 2, cw, ch).to_image();
        }
        let (nw, nh) = if logo { (side(pw, 1), side(ph, 1)) } else { (side(p.width() as f64, w), side(p.height() as f64, h)) };
        let mut p = imageops::resize(&p, nw, nh, imageops::FilterType::Lanczos3);
        if !logo { p = imageops::crop_imm(&p, (nw - w) / 2, (nh - h) / 2, w, h).to_image(); }
        let (x, y) = if logo { (2, (h - nh) / 2) } else { (0, 0) };
        for (px, py, c) in p.enumerate_pixels() {
            let o = im.get_pixel_mut(px + x, py + y);
            let a = c[3] as u32;
            if logo { *o = Rgba(std::array::from_fn(|i| if i == 3 { c[3] } else if a == 0 { 0 } else { (c[i] as u32 * 255 / a).min(255) as u8 })); }
            else { *o = Rgba(std::array::from_fn(|i| if i == 3 { 255 } else { (c[i] as u32 + o[i] as u32 * (255 - a) / 255).min(255) as u8 })); }
        }
        Ok(im)
    }

    fn write(self, path: Option<&Path>, meta: &Path) -> Res<()> {
        let im = imageops::flip_vertical(&self.render(path)?); // ces fichiers commencent par le bas
        let (w, h) = self.size();
        let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        out.extend((w as u16).to_le_bytes());
        out.extend((h as u16).to_le_bytes());
        out.extend(if self.alpha() { [32, 8] } else { [24, 0] });
        for c in im.pixels() {
            out.extend([c[2], c[1], c[0]]);
            if self.alpha() { out.push(c[3]); }
        }
        out.extend([0; 8]);
        out.extend(b"TRUEVISION-XFILE.\0");
        let p = meta.join(self.file());
        at(fs::write(&p, out), &p)
    }
}

/// Les six premières secondes d'un WAV de 48000 Hz, stéréo, 16 bits.
fn wav(d: &[u8]) -> Option<&[u8]> {
    if d.get(..4)? != b"RIFF" || d.get(8..12)? != b"WAVE" { return None; }
    let (mut pos, mut good) = (12, false);
    loop {
        let size = u32::from_le_bytes(d.get(pos + 4..pos + 8)?.try_into().ok()?) as usize;
        let body = &d[pos + 8..];
        match &d[pos..pos + 4] {
            b"fmt " => {
                let le = |i: usize| Some(u16::from_le_bytes([*body.get(i)?, *body.get(i + 1)?]));
                let pcm = le(0)? == 1 || (le(0)? == 0xFFFE && le(24)? == 1);
                good = pcm && le(2)? == 2 && body.get(4..8)? == 48000u32.to_le_bytes() && le(14)? == 16;
            }
            b"data" => { let n = size.min(body.len()).min(48000 * 4 * 6); return good.then(|| &body[..n / 4 * 4]); }
            _ => {}
        }
        pos = pos.checked_add(8 + size + size % 2)?;
    }
}

/// Contenu de bootSound.btsnd : une seconde de silence sans fichier.
pub fn sound(path: Option<&Path>) -> Res<Vec<u8>> {
    let mut pcm = vec![0; 48000 * 4];
    if let Some(p) = path {
        let d = at(fs::read(p), p)?;
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("btsnd")) { return Ok(d); }
        pcm = wav(&d).ok_or("Le son de démarrage doit être un WAV de 48000 Hz, stéréo, 16 bits (ou un .btsnd).")?.to_vec();
        for s in pcm.chunks_exact_mut(2) { s.swap(0, 1); }
    }
    let mut out = 2u32.to_be_bytes().to_vec();
    out.extend((pcm.len() as u32 / 4).to_be_bytes());
    out.extend(pcm);
    Ok(out)
}

// ---------------------------------------------------------------- le dossier

/// Copie un dossier -> nombre de fichiers.
fn copy_dir(from: &Path, to: &Path) -> Res<usize> {
    at(fs::create_dir_all(to), to)?;
    let mut n = 0;
    for e in at(fs::read_dir(from), from)? {
        let (src, name) = { let e = at(e, from)?; (e.path(), e.file_name()) };
        if src.is_dir() { n += copy_dir(&src, &to.join(name))?; } else { at(fs::copy(&src, to.join(name)), &src)?; n += 1; }
    }
    Ok(n)
}

impl NewGame {
    /// Fabrique le dossier du jeu -> son title ID.
    pub fn make(&self, out: &Path) -> Res<u64> {
        let out = at(std::path::absolute(out), out)?;
        let (name, publisher) = (self.name.trim(), if self.publisher.trim().is_empty() { "Homebrew" } else { self.publisher.trim() });
        if name.is_empty() { return Err("Il faut un nom au jeu.".into()); }
        if name.chars().chain(publisher.chars()).any(|c| c < ' ') { return Err("Le nom et le créateur tiennent sur une ligne chacun.".into()); }
        let title_id = title_id_of(name, self.title_id.as_deref())?;
        must_be_free(&out)?;
        if self.content.as_ref().is_some_and(|c| inside(&out, c)) { return Err("Le nouveau dossier ne peut pas être dans le dossier des fichiers.".into()); }
        let room = ((code_size(&self.rpx)? * 5 / 4).div_ceil(0x100_0000) * 0x100_0000).clamp(0x0200_0000, 0x0E00_0000) as u32;
        let was = out.is_dir();
        let result = self.fill(&out, name, publisher, &title_id, room);
        if result.is_err() {
            for d in ["code", "meta", "content"] { let _ = fs::remove_dir_all(out.join(d)); } // il était vide avant
            if !was { let _ = fs::remove_dir(&out); }
        }
        result.map(|_| u64::from_str_radix(&title_id, 16).unwrap())
    }

    fn fill(&self, out: &Path, name: &str, publisher: &str, title_id: &str, room: u32) -> Res<()> {
        let (code, meta, content) = (out.join("code"), out.join("meta"), out.join("content"));
        for d in [&code, &meta] { at(fs::create_dir_all(d), d)?; }
        at(fs::copy(&self.rpx, code.join("game.rpx")), &self.rpx)?;
        let group = format!("0000{}", &title_id[12..]);
        let tv = self.tv.as_deref();
        for (p, b) in [
            (code.join("app.xml"), app_xml(title_id, &group).into_bytes()),
            (code.join("cos.xml"), cos_xml("game.rpx", room).into_bytes()),
            (meta.join("meta.xml"), meta_xml(title_id, &group, &format!("H{}", &title_id[13..]), name, publisher).into_bytes()),
            (meta.join("bootSound.btsnd"), sound(self.sound.as_deref())?),
            (meta.join("bootMovie.h264"), MOVIE.to_vec()),
        ] { at(fs::write(&p, b), &p)?; }
        Pic::Icon.write(self.icon.as_deref(), &meta)?;
        Pic::Tv.write(tv, &meta)?;
        Pic::Gamepad.write(self.gamepad.as_deref().or(tv), &meta)?;
        Pic::Logo.write(self.logo.as_deref(), &meta)?;
        let n = match &self.content { Some(c) => copy_dir(c, &content)?, None => { at(fs::create_dir_all(&content), &content)?; 0 } };
        if n == 0 { let p = content.join("readme.txt"); at(fs::write(&p, "A package cannot have an empty content folder.\n"), &p)?; }
        Ok(())
    }
}
