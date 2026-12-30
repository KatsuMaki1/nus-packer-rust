//! Transforme un dossier de jeu (code/, content/, meta/) en paquet chiffré que prend un installateur de titres Wii U.
//!
//! Un paquet a des parties numérotées. La partie 0 est la liste des fichiers (FST), les autres contiennent les fichiers,
//! chacun à un multiple de 32 octets. Une partie simple est un seul flux AES-CBC. Une partie hachée est faite de blocs de
//! 64 Ko : 1 Ko d'empreintes puis 63 Ko de données. La disposition suit celle de NUSPacker, de Maschell.
use crate::{at, Res};
use aes::Aes128;
use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, BlockEncryptMut, InnerIvInit, KeyInit};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};

pub type Key = [u8; 16];
type Hash = [u8; 20];

const PLAIN: u16 = 0x2001;
const HASHED: u16 = 0x2003;
const DATA: usize = 0xFC00;
const BLOCK: usize = 0x10000;
const PAD: u64 = 0x8000;
/// Blocs traités d'un coup, répartis sur tous les cœurs (32 Mo).
const BATCH: usize = 512;
/// Taille des fichiers d'une partie : avec les empreintes elle reste sous 4 Go, le maximum du FAT32.
pub const LIMIT: u64 = (0xBFFF_FFFFu32 as f64 * 0.975) as u64;

/// Avancement d'un travail, lu par l'interface pendant qu'il tourne, et sa demande d'arrêt.
#[derive(Default)]
pub struct Job {
    pub cancel: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// 1 : chiffrement, 2 : relecture.
    pub phase: AtomicU8,
}

impl Job {
    fn begin(&self, phase: u8, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
        self.phase.store(phase, Relaxed);
    }
    fn tick(&self, n: u64) -> Res<()> {
        self.done.fetch_add(n, Relaxed);
        if self.cancel.load(Relaxed) { Err("Arrêté.".into()) } else { Ok(()) }
    }
    /// Avancement de la phase en cours, de 0 à 1.
    pub fn fraction(&self) -> f32 {
        (self.done.load(Relaxed) as f64 / self.total.load(Relaxed).max(1) as f64).min(1.0) as f32
    }
}

fn encrypt(aes: &Aes128, iv: Key, b: &mut [u8]) {
    let n = b.len();
    cbc::Encryptor::inner_iv_init(aes.clone(), &iv.into()).encrypt_padded_mut::<NoPadding>(b, n).expect("multiple de 16");
}

fn decrypt(aes: &Aes128, iv: Key, b: &mut [u8]) -> Res<()> {
    cbc::Decryptor::inner_iv_init(aes.clone(), &iv.into()).decrypt_padded_mut::<NoPadding>(b).map(drop)
        .map_err(|_| "Le paquet n'est pas bon : taille d'une partie".into())
}

fn iv_of(b: &[u8]) -> Key {
    let mut iv = [0; 16];
    iv[..b.len()].copy_from_slice(b);
    iv
}

fn up(n: u64, to: u64) -> u64 { n.div_ceil(to) * to }
fn sha1(b: &[u8]) -> Hash { Sha1::digest(b).into() }
fn sha256(b: &[u8]) -> [u8; 32] { Sha256::digest(b).into() }

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut b = [0; N];
    getrandom::getrandom(&mut b).map_err(|e| format!("Pas de nombres aléatoires : {e}"))?;
    Ok(b)
}

pub fn key_of(s: &str) -> Res<Key> {
    let s: Vec<u8> = s.trim_start_matches('\u{feff}').bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if s.len() != 32 || !s.iter().all(u8::is_ascii_hexdigit) {
        return Err("Ce n'est pas une common key : elle a 32 caractères, 0-9 et A-F.".into());
    }
    let s = String::from_utf8(s).unwrap();
    Ok(std::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()))
}

// ---------------------------------------------------------------- dossier du jeu

pub struct Part {
    pub kind: u16,
    group: u32,
    parent: u64,
    flags: u16,
    /// Numéros des fichiers dans `Plan::entries`.
    pub files: Vec<usize>,
    /// Place prise par les fichiers.
    pub used: u64,
    size: u64,
    hash: Hash,
}

impl Part {
    fn new(kind: u16, group: u32, parent: u64, flags: u16) -> Self {
        Part { kind, group, parent, flags, files: vec![], used: 0, size: 0, hash: [0; 20] }
    }
    pub fn hashed(&self) -> bool { self.kind == HASHED }
}

pub struct Entry {
    path: PathBuf,
    /// Chemin dans le jeu, avec des `/`.
    pub rel: String,
    name: String,
    dir: bool,
    up: usize,
    /// Pour un dossier : numéro de la première entrée qui n'est plus dedans.
    end: usize,
    part: Option<usize>,
    at: u64,
    pub size: u64,
}

fn walk(path: PathBuf, rel: String, up: usize, out: &mut Vec<Entry>) -> Res<()> {
    let me = out.len();
    let name = rel.rsplit('/').next().unwrap().to_string();
    out.push(Entry { path: path.clone(), rel: rel.clone(), name, dir: true, up, end: 0, part: None, at: 0, size: 0 });
    let mut kids = vec![];
    for e in at(fs::read_dir(&path), &path)? {
        let p = at(e, &path)?.path();
        let name = p.file_name().unwrap().to_str().ok_or_else(|| format!("Nom illisible : {}", p.display()))?.to_string();
        let m = at(fs::metadata(&p), &p)?;
        kids.push((m.is_dir(), name.to_uppercase(), name, p, m.len()));
    }
    kids.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1))); // les fichiers d'abord, puis les dossiers
    for (dir, _, name, p, size) in kids {
        let rel = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if dir {
            walk(p, rel, me, out)?;
        } else {
            let end = out.len() + 1;
            out.push(Entry { path: p, rel, name, dir: false, up: me, end, part: None, at: 0, size });
        }
    }
    if out.len() == me + 1 && me > 0 { out.pop(); } // un paquet ne peut pas contenir de dossier vide
    else { out[me].end = out.len(); }
    Ok(())
}

/// Ce que disent app.xml et compagnie.
#[derive(Clone, Copy)]
pub struct Info {
    pub title_id: u64,
    pub version: u16,
    group: u16,
    system: u64,
    kind: u32,
}

/// Un dossier de jeu contrôlé, et quel fichier va dans quelle partie. Rien n'est encore écrit.
pub struct Plan {
    pub folder: PathBuf,
    pub info: Info,
    pub entries: Vec<Entry>,
    pub parts: Vec<Part>,
    /// Nom du jeu dans meta.xml.
    pub name: String,
}

/// Le texte entre `<tag ...>` et le `<` suivant.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    xml.match_indices(&open).find_map(|(i, _)| {
        let rest = &xml[i + open.len()..];
        if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') { return None; }
        let body = &rest[rest.find('>')? + 1..];
        Some(body[..body.find('<')?].trim())
    })
}

fn read_xml(p: &Path) -> Res<String> { at(fs::read_to_string(p), p) }

fn look(folder: &Path, entries: &[Entry]) -> Res<(Info, String)> {
    for d in ["code", "content", "meta"] {
        if !entries.iter().any(|e| e.dir && e.rel == d) {
            return Err(format!("Il faut code, content et meta dans le dossier, chacun avec quelque chose dedans. Vide ou absent : {d}"));
        }
    }
    for n in ["code/app.xml", "code/cos.xml", "meta/meta.xml"] {
        if !entries.iter().any(|e| !e.dir && e.rel == n) { return Err(format!("Il manque {n}")); }
    }
    let mut extra: Vec<String> = at(fs::read_dir(folder), folder)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !["code", "content", "meta"].contains(&n.as_str())).collect();
    extra.sort();
    if !extra.is_empty() {
        extra.truncate(5);
        return Err(format!("Seuls code, content et meta ont leur place dans le dossier du jeu, pas : {}", extra.join(", ")));
    }
    let app = read_xml(&folder.join("code/app.xml"))?;
    let hex = |n: &str| tag(&app, n).and_then(|v| u64::from_str_radix(v, 16).ok()).ok_or_else(|| format!("code/app.xml n'a pas de {n} correct"));
    let title_id = hex("title_id")?;
    let kind = hex("app_type")?;
    if title_id >> 32 != 0x0005_0000 || kind != 0x8000_0000 {
        return Err(format!("Le title ID {} n'est pas un jeu (00050000-xxxxxxxx, app_type 80000000). Les mises à jour, DLC et titres \
            système ne se font pas ici : un mauvais titre système peut casser une console.", crate::dashed(title_id)));
    }
    let version = u16::try_from(hex("title_version")?).map_err(|_| "code/app.xml : title_version est trop grand".to_string())?;
    let info = Info { title_id, version, group: hex("group_id")? as u16, system: hex("os_version")?, kind: kind as u32 };
    let meta = read_xml(&folder.join("meta/meta.xml"))?;
    if tag(&meta, "title_id").and_then(|v| u64::from_str_radix(v, 16).ok()) != Some(title_id) {
        return Err("meta/meta.xml n'a pas le même title ID que code/app.xml".into());
    }
    let cos = read_xml(&folder.join("code/cos.xml"))?;
    let program = tag(&cos, "argstr").and_then(|v| v.split_whitespace().next()).unwrap_or("");
    if program.is_empty() || !folder.join("code").join(program).is_file() {
        return Err(format!("code/cos.xml lance un programme qui n'est pas dans code : {}", if program.is_empty() { "(aucun)" } else { program }));
    }
    let name = ["longname_fr", "longname_en", "longname_ja"].iter().filter_map(|n| tag(&meta, n)).find(|n| !n.is_empty()).unwrap_or("Sans nom");
    let name = name.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    Ok((info, name))
}

impl Plan {
    /// Lit le dossier d'un jeu, dit ce qui ne va pas, et répartit les fichiers.
    pub fn new(folder: &Path) -> Res<Plan> {
        let folder = at(std::path::absolute(folder), folder)?;
        if !folder.is_dir() { return Err(format!("Ce dossier n'existe pas : {}", folder.display())); }
        let mut entries = vec![];
        walk(folder.clone(), String::new(), 0, &mut entries)?;
        let (info, name) = look(&folder, &entries)?;
        if let Some(e) = entries.iter().find(|e| e.size > LIMIT) {
            return Err(format!("Trop gros pour un seul fichier ({:.1} Go, {:.1} au maximum) : {}", e.size as f64 / 1e9, LIMIT as f64 / 1e9, e.rel));
        }
        let mut plan = Plan { folder, info, entries, parts: vec![Part::new(PLAIN, 0, 0, 0)], name };
        plan.divide()?;
        Ok(plan)
    }

    fn give(&mut self, files: &[usize], make: impl Fn() -> Part, limit: u64) {
        let first = self.parts.len();
        self.parts.push(make());
        let mut total = 0;
        for &n in files {
            let size = self.entries[n].size;
            if total > 0 && total + size > limit { self.parts.push(make()); total = 0; }
            total += size;
            self.entries[n].part = Some(self.parts.len() - 1);
            let mut d = n;
            while d != 0 { d = self.entries[d].up; self.entries[d].part = Some(first); }
        }
    }

    /// Quel fichier va dans quelle partie.
    fn divide(&mut self) -> Res<()> {
        let (group, title_id) = (self.info.group as u32, self.info.title_id);
        let plain = || Part::new(PLAIN, 0, 0, 0);
        let meta = || Part::new(HASHED, 0x400, 0, 0x40);
        let rel = |s: &Self, i: usize| s.entries[i].rel.clone();
        let files: Vec<usize> = (0..self.entries.len()).filter(|&i| !self.entries[i].dir).collect();
        let named = |s: &Self, n: &str| files.iter().copied().filter(|&i| s.entries[i].rel == n).collect::<Vec<_>>();
        for (n, hashed) in [("code/app.xml", false), ("code/cos.xml", false), ("meta/meta.xml", true)] {
            let f = named(self, n);
            if hashed { self.give(&f, meta, u64::MAX) } else { self.give(&f, plain, u64::MAX) }
        }
        let alone = ["meta/bootMovie.h264", "meta/bootLogoTex.tga"];
        let f: Vec<usize> = files.iter().copied().filter(|&i| {
            let r = rel(self, i);
            r.starts_with("meta/") && r != "meta/meta.xml" && !alone.contains(&r.as_str())
        }).collect();
        self.give(&f, meta, u64::MAX);
        for n in alone {
            let f = named(self, n);
            if !f.is_empty() { self.give(&f, meta, u64::MAX); }
        }
        let program = |r: &str| r.ends_with(".rpx") || r.ends_with(".rpl");
        for programs in [true, false] { // les programmes d'abord, puis le reste de code
            for &i in &files {
                let r = rel(self, i);
                if r.starts_with("code/") && self.entries[i].part.is_none() && program(&r) == programs { self.give(&[i], plain, u64::MAX); }
            }
        }
        let f: Vec<usize> = files.iter().copied().filter(|&i| self.entries[i].rel.starts_with("content/")).collect();
        self.give(&f, || Part::new(HASHED, group, title_id, 0x400), LIMIT);
        for &i in &files {
            let e = &mut self.entries[i];
            let part = &mut self.parts[e.part.ok_or_else(|| format!("Pas de place pour {}", e.rel))?];
            e.at = part.used;
            part.used += up(e.size, 32);
            part.files.push(i);
        }
        if self.parts.len() > 0x100 { return Err("Trop de parties : il y a trop de fichiers dans code.".into()); }
        Ok(())
    }

    /// Taille de tous les fichiers.
    pub fn total(&self) -> u64 { self.parts.iter().map(|p| p.used).sum() }
    pub fn file_count(&self) -> usize { self.entries.iter().filter(|e| !e.dir).count() }

    fn file_list(&self) -> Vec<u8> {
        let mut head = b"FST\0".to_vec();
        head.extend(0x20u32.to_be_bytes());
        head.extend((self.parts.len() as u32).to_be_bytes());
        head.extend([0; 20]);
        let mut pos = 0u32;
        for (i, p) in self.parts.iter().enumerate() {
            let n = (p.size / PAD) as u32;
            let shown = if i == 0 { 0 } else if p.hashed() { n.saturating_sub((n / 64 + 1) * 2) } else { n };
            head.extend(pos.to_be_bytes());
            head.extend(shown.to_be_bytes());
            head.extend(p.parent.to_be_bytes());
            head.extend(p.group.to_be_bytes());
            head.push(if i == 0 { 0 } else if p.hashed() { 2 } else { 1 });
            head.extend([0; 11]);
            pos += if i == 0 { 2 } else { n };
        }
        let mut names = vec![0u8];
        for (i, e) in self.entries.iter().enumerate() {
            if i == 0 {
                for v in [1 << 24, 0, self.entries.len() as u32, 0] { head.extend(v.to_be_bytes()); }
                continue;
            }
            let (a, b) = if e.dir { (e.up as u32, e.end as u32) } else { ((e.at >> 5) as u32, e.size as u32) };
            let part = e.part.unwrap_or(0);
            head.extend(((e.dir as u32) << 24 | names.len() as u32).to_be_bytes());
            head.extend(a.to_be_bytes());
            head.extend(b.to_be_bytes());
            head.extend(self.parts[part].flags.to_be_bytes());
            head.extend((part as u16).to_be_bytes());
            names.extend(e.name.as_bytes());
            names.push(0);
        }
        head.extend(names);
        head.resize(up(head.len() as u64, PAD) as usize, 0);
        head
    }
}

// ---------------------------------------------------------------- écriture

/// Les fichiers d'une partie, les uns après les autres, chacun complété à 32 octets avec des zéros.
struct Stream<'a> { files: std::vec::IntoIter<&'a Entry>, now: Option<(File, &'a Entry, u64)>, zeros: usize }

impl<'a> Stream<'a> {
    fn new(plan: &'a Plan, part: &Part) -> Self {
        Stream { files: part.files.iter().map(|&i| &plan.entries[i]).collect::<Vec<_>>().into_iter(), now: None, zeros: 0 }
    }
    /// Remplit `buf` autant que possible -> octets écrits, moins que `buf` seulement à la fin.
    fn fill(&mut self, buf: &mut [u8]) -> Res<usize> {
        let mut n = 0;
        while n < buf.len() {
            if self.zeros > 0 {
                let k = self.zeros.min(buf.len() - n);
                buf[n..n + k].fill(0);
                self.zeros -= k;
                n += k;
            } else if let Some((f, e, left)) = &mut self.now {
                let k = at(f.read(&mut buf[n..]), &e.path)?;
                if k as u64 > *left || (k == 0 && *left > 0) { return Err(format!("{} a changé pendant la lecture", e.path.display())); }
                *left -= k as u64;
                n += k;
                if k == 0 { self.zeros = (up(e.size, 32) - e.size) as usize; self.now = None; }
            } else if let Some(e) = self.files.next() {
                self.now = Some((at(File::open(&e.path), &e.path)?, e, e.size));
            } else { break; }
        }
        Ok(n)
    }
}

/// Un groupe de 16 empreintes, complété avec des zéros.
fn group(level: &[Hash], i: usize) -> [u8; 320] {
    let mut out = [0; 320];
    for (o, h) in out.chunks_exact_mut(20).zip(level.iter().skip(i * 16).take(16)) { o.copy_from_slice(h); }
    out
}

fn part_name(no: usize, ext: &str) -> String { format!("{no:08X}.{ext}") }

/// Écrit une partie -> sa taille et son empreinte.
fn write_part(plan: &Plan, no: usize, out: &Path, aes: &Aes128, job: &Job) -> Res<(u64, Hash)> {
    let part = &plan.parts[no];
    let app = out.join(part_name(no, "app"));
    let mut f = at(File::create(&app), &app)?;
    let first = iv_of(&(no as u16).to_be_bytes());
    let mut size = 0u64;
    let mut src = Stream::new(plan, part);
    if !part.hashed() {
        let (mut h, mut iv, mut buf) = (Sha1::new(), first, vec![0; 4 << 20]);
        loop {
            let n = src.fill(&mut buf)?;
            if n == 0 { break; }
            let full = up(n as u64, PAD) as usize;
            buf[n..full].fill(0);
            let b = &mut buf[..full];
            h.update(&*b);
            encrypt(aes, iv, b);
            iv = b[full - 16..].try_into().unwrap();
            at(f.write_all(b), &app)?;
            size += full as u64;
            job.tick(n as u64)?;
        }
        return Ok((size, h.finalize().into()));
    }
    // Premier passage : les empreintes. Comme l'outil d'origine, il y a toujours un bloc entamé à la fin, même vide.
    let mut data = vec![0; BATCH * DATA];
    let blocks = part.used as usize / DATA + 1;
    let read = |src: &mut Stream, data: &mut [u8]| -> Res<u64> {
        let n = src.fill(data)?;
        data[n..].fill(0);
        Ok(n as u64)
    };
    let mut level = [Vec::with_capacity(blocks), vec![], vec![], vec![]];
    while level[0].len() < blocks {
        let k = (blocks - level[0].len()).min(BATCH);
        let n = read(&mut src, &mut data[..k * DATA])?;
        level[0].par_extend(data[..k * DATA].par_chunks_exact(DATA).map(sha1));
        job.tick(n / 2)?;
    }
    for k in 1..4 { level[k] = (0..blocks / 16usize.pow(k as u32) + 1).map(|i| sha1(&group(&level[k - 1], i))).collect(); }
    let h3 = level[3].concat();
    let p = out.join(part_name(no, "h3"));
    at(fs::write(&p, &h3), &p)?;
    // Deuxième passage : le chiffrement, chaque bloc indépendamment.
    let mut src = Stream::new(plan, part);
    let mut enc = vec![0; BATCH * BLOCK];
    let mut start = 0;
    while start < blocks {
        let k = (blocks - start).min(BATCH);
        let n = read(&mut src, &mut data[..k * DATA])?;
        enc[..k * BLOCK].par_chunks_exact_mut(BLOCK).zip(data[..k * DATA].par_chunks_exact(DATA)).enumerate().for_each(|(j, (o, d))| {
            let i = start + j;
            let (h, body) = o.split_at_mut(0x400);
            h.fill(0);
            h[..320].copy_from_slice(&group(&level[0], i / 16));
            h[320..640].copy_from_slice(&group(&level[1], i / 256));
            h[640..960].copy_from_slice(&group(&level[2], i / 4096));
            h[1] ^= no as u8;
            encrypt(aes, first, h);
            body.copy_from_slice(d);
            encrypt(aes, iv_of(&level[0][i][..16]), body);
        });
        at(f.write_all(&enc[..k * BLOCK]), &app)?;
        start += k;
        job.tick(n - n / 2)?;
    }
    Ok((blocks as u64 * BLOCK as u64, sha1(&h3)))
}

fn put(b: &mut [u8], pos: usize, what: &[u8]) { b[pos..pos + what.len()].copy_from_slice(what); }

/// La table des parties, comme dans title.tmd.
fn tmd(plan: &Plan) -> Vec<u8> {
    let i = &plan.info;
    let mut t = vec![0; 0xB04];
    for (no, p) in plan.parts.iter().enumerate() {
        t.extend((no as u32).to_be_bytes());
        t.extend((no as u16).to_be_bytes());
        t.extend(p.kind.to_be_bytes());
        t.extend(p.size.to_be_bytes());
        t.extend(p.hash);
        t.extend([0; 12]);
    }
    let count = (plan.parts.len() as u16).to_be_bytes();
    put(&mut t, 0, &0x10004u32.to_be_bytes());
    put(&mut t, 0x140, b"Root-CA00000003-CP0000000b");
    put(&mut t, 0x180, &(1u32 << 24).to_be_bytes());
    put(&mut t, 0x184, &i.system.to_be_bytes());
    put(&mut t, 0x18C, &i.title_id.to_be_bytes());
    put(&mut t, 0x194, &0x100u32.to_be_bytes());
    put(&mut t, 0x198, &i.group.to_be_bytes());
    put(&mut t, 0x19A, &i.kind.to_be_bytes());
    put(&mut t, 0x1DC, &i.version.to_be_bytes());
    put(&mut t, 0x1DE, &count);
    put(&mut t, 0x206, &count);
    let rows = sha256(&t[0xB04..]);
    put(&mut t, 0x208, &rows);
    let infos = sha256(&t[0x204..0xB04]);
    put(&mut t, 0x1E4, &infos);
    t
}

/// Le ticket. Il n'est pas signé par Nintendo : il ne s'installe que sur une console avec un custom firmware.
fn ticket(title_id: u64, common_key: &Key, title_key: &Key) -> Res<Vec<u8>> {
    let mut t = vec![0; 0x350];
    let id = title_id.to_be_bytes();
    let mut locked = *title_key;
    encrypt(&Aes128::new(common_key.into()), iv_of(&id), &mut locked);
    put(&mut t, 0, &0x10004u32.to_be_bytes());
    put(&mut t, 4, &random::<0x100>()?);
    put(&mut t, 0x140, b"Root-CA00000003-XS0000000c");
    put(&mut t, 0x1BC, &[1, 0, 0]);
    put(&mut t, 0x1BF, &locked);
    put(&mut t, 0x1CF, &[0, 0, 5]);
    put(&mut t, 0x1D2, &random::<6>()?);
    put(&mut t, 0x1DC, &id);
    put(&mut t, 0x1E4, &[0, 0, 0, 0x11]);
    put(&mut t, 0x1F3, &[5]);
    put(&mut t, 0x2A4, &[0, 1, 0, 0x14, 0, 0, 0, 0xAC, 0, 0, 0, 0x14, 0, 1, 0, 0x14, 0, 0, 0, 0, 0, 0, 0, 0x28, 0, 0, 0, 1,
        0, 0, 0, 0x84, 0, 0, 0, 0x84, 0, 3, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 1]);
    Ok(t)
}

/// Les noms des certificats, pas les certificats.
fn cert() -> Vec<u8> {
    let mut c = vec![0; 0xA00];
    for (pos, b) in [(0, &b"\0\x01\0\x03"[..]), (0x400, b"\0\x01\0\x04"), (0x700, b"\0\x01\0\x04"), (0x240, b"Root"), (0x280, b"\0\0\0\x01CA00000003"),
        (0x540, b"Root-CA00000003"), (0x580, b"\0\0\0\x01CP0000000b"), (0x840, b"Root-CA00000003"), (0x880, b"\0\0\0\x01XS0000000c")] { put(&mut c, pos, b); }
    c
}

fn make(plan: &mut Plan, out: &Path, common_key: &Key, title_key: &Key, job: &Job) -> Res<u64> {
    let total = plan.total();
    job.begin(1, total);
    let need = total as f64 * 1.03 + (64u32 << 20) as f64;
    if (at(fs4::available_space(out), out)? as f64) < need { return Err(format!("Pas assez de place sur le disque : il faut {:.1} Go", need / 1e9)); }
    let aes = Aes128::new(title_key.into());
    for no in 1..plan.parts.len() { (plan.parts[no].size, plan.parts[no].hash) = write_part(plan, no, out, &aes, job)?; }
    let mut fst = plan.file_list();
    (plan.parts[0].size, plan.parts[0].hash) = (fst.len() as u64, sha1(&fst));
    encrypt(&aes, [0; 16], &mut fst);
    for (n, b) in [("00000000.app", fst), ("title.tmd", tmd(plan)), ("title.tik", ticket(plan.info.title_id, common_key, title_key)?), ("title.cert", cert())] {
        let p = out.join(n);
        at(fs::write(&p, b), &p)?;
    }
    Ok(at(fs::read_dir(out), out)?.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
}

/// `child` est `parent` ou un dossier dedans.
pub(crate) fn inside(child: &Path, parent: &Path) -> bool {
    let norm = |p: &Path| {
        let p = std::path::absolute(p).unwrap_or(p.into());
        if cfg!(windows) { PathBuf::from(p.to_string_lossy().to_lowercase()) } else { p }
    };
    norm(child).starts_with(norm(parent))
}

/// Un dossier où l'on peut écrire : il n'existe pas, ou il est vide.
pub(crate) fn must_be_free(out: &Path) -> Res<()> {
    if out.exists() && !(out.is_dir() && at(fs::read_dir(out), out)?.next().is_none()) {
        return Err(format!("Il y a déjà quelque chose ici, choisis un autre dossier : {}", out.display()));
    }
    Ok(())
}

/// Fait le paquet, puis le relit et le compare au dossier du jeu.
/// `common_key` ne sert qu'à chiffrer `title_key` dans le ticket. -> octets, fichiers
pub fn pack(folder: &Path, out: &Path, common_key: &Key, title_key: Option<Key>, job: &Job) -> Res<(u64, usize)> {
    let mut plan = Plan::new(folder)?;
    let out = at(std::path::absolute(out), out)?;
    if inside(&out, &plan.folder) { return Err("Le paquet ne peut pas aller dans le dossier du jeu.".into()); }
    must_be_free(&out)?;
    let mut busy = out.clone().into_os_string();
    busy.push(".busy");
    let busy = PathBuf::from(busy);
    if busy.exists() { return Err(format!("Il reste un dossier d'un essai interrompu, supprime-le d'abord : {}", busy.display())); }
    at(fs::create_dir_all(&busy), &busy)?;
    let title_key = match title_key { Some(k) => k, None => random()? };
    let result = (|| {
        let size = make(&mut plan, &busy, common_key, &title_key, job)?;
        let report = check(&busy, Some(folder), common_key, job)?;
        if out.is_dir() { at(fs::remove_dir(&out), &out)?; }
        at(fs::rename(&busy, &out), &out)?;
        Ok((size, report.files))
    })();
    if result.is_err() { let _ = fs::remove_dir_all(&busy); } // seulement ce qui vient d'être fait ici
    result
}

// ---------------------------------------------------------------- relecture

fn need(ok: bool, what: impl std::fmt::Display) -> Res<()> {
    if ok { Ok(()) } else { Err(format!("Le paquet n'est pas bon : {what}")) }
}

fn cut(b: &[u8], pos: usize, n: usize) -> Res<&[u8]> {
    pos.checked_add(n).and_then(|end| b.get(pos..end)).ok_or_else(|| "Le paquet n'est pas bon : il est coupé".into())
}
fn be32(b: &[u8], pos: usize) -> Res<u32> { Ok(u32::from_be_bytes(cut(b, pos, 4)?.try_into().unwrap())) }
fn be16(b: &[u8], pos: usize) -> Res<u16> { Ok(u16::from_be_bytes(cut(b, pos, 2)?.try_into().unwrap())) }

struct Row { kind: u16, size: u64, hash: Hash }

/// Le contenu déchiffré d'une partie, par morceaux, chacun contrôlé.
struct Plain<'a> { f: File, no: usize, row: &'a Row, aes: &'a Aes128, job: &'a Job, done: u64, iv: Key, sha: Sha1, h3: Vec<u8> }

impl<'a> Plain<'a> {
    fn open(out: &Path, no: usize, row: &'a Row, aes: &'a Aes128, job: &'a Job) -> Res<Self> {
        let p = out.join(part_name(no, "app"));
        let f = at(File::open(&p), &p)?;
        need(at(f.metadata(), &p)?.len() == row.size && (row.kind == PLAIN || row.size % BLOCK as u64 == 0), format!("taille de {no:08X}"))?;
        let mut h3 = vec![];
        if row.kind != PLAIN {
            let p = out.join(part_name(no, "h3"));
            h3 = at(fs::read(&p), &p)?;
            need(sha1(&h3) == row.hash, format!("{no:08X}.h3"))?;
        }
        Ok(Plain { f, no, row, aes, job, done: 0, iv: iv_of(&(no as u16).to_be_bytes()), sha: Sha1::new(), h3 })
    }

    /// Le morceau suivant, vide à la fin.
    fn next(&mut self) -> Res<Vec<u8>> {
        let mut b = vec![0; (self.row.size - self.done).min((BATCH * BLOCK) as u64) as usize];
        self.f.read_exact(&mut b).map_err(|e| format!("{:08X}.app : {e}", self.no))?;
        if b.is_empty() { return Ok(b); }
        let start = self.done as usize / BLOCK;
        self.done += b.len() as u64;
        if self.row.kind == PLAIN {
            let last = iv_of(cut(&b, b.len().saturating_sub(16), 16)?);
            decrypt(self.aes, self.iv, &mut b)?;
            self.iv = last;
            self.sha.update(&b);
            if self.done == self.row.size { need(self.sha.finalize_reset().as_slice() == self.row.hash, format!("empreinte de {:08X}", self.no))?; }
        } else {
            let (aes, iv, no, h3) = (self.aes, self.iv, self.no, &self.h3);
            b.par_chunks_exact_mut(BLOCK).enumerate().try_for_each(|(j, b)| {
                let i = start + j;
                let (t, d) = b.split_at_mut(0x400);
                decrypt(aes, iv, t)?;
                t[1] ^= no as u8;
                let slot = |level: usize, n: usize| &t[level * 320 + n * 20..level * 320 + n * 20 + 20];
                decrypt(aes, iv_of(&slot(0, i % 16)[..16]), d)?;
                need(sha1(d) == slot(0, i % 16) && sha1(&t[..320]) == slot(1, i / 16 % 16) && sha1(&t[320..640]) == slot(2, i / 256 % 16)
                    && h3.get(i / 4096 * 20..i / 4096 * 20 + 20) == Some(&sha1(&t[640..960])[..]), format!("{no:08X}, bloc {i}"))
            })?;
            // Ne garder que les données, sans les empreintes.
            let blocks = b.len() / BLOCK;
            for j in 0..blocks { b.copy_within(j * BLOCK + 0x400..(j + 1) * BLOCK, j * DATA); }
            b.truncate(blocks * DATA);
        }
        self.job.tick(if self.row.kind == PLAIN { b.len() } else { b.len() / DATA * BLOCK } as u64)?;
        Ok(b)
    }
}

#[derive(Debug)]
pub struct Report {
    pub title_id: u64,
    pub version: u16,
    pub parts: usize,
    pub files: usize,
    /// Taille des parties chiffrées.
    pub size: u64,
    /// Chemin et taille de chaque fichier.
    pub list: Vec<(String, u64)>,
}

/// Relit un paquet comme le fait la console : toutes les empreintes, et chaque fichier comparé à l'original si `folder` est donné.
pub fn check(out: &Path, folder: Option<&Path>, common_key: &Key, job: &Job) -> Res<Report> {
    let read = |n: &str| { let p = out.join(n); at(fs::read(&p), &p) };
    let (tik, tmd) = (read("title.tik")?, read("title.tmd")?);
    let id = cut(&tik, 0x1DC, 8)?;
    let mut title_key: Key = cut(&tik, 0x1BF, 16)?.try_into().unwrap();
    decrypt(&Aes128::new(common_key.into()), iv_of(id), &mut title_key)?;
    let aes = Aes128::new(&title_key.into());
    let rows = cut(&tmd, 0xB04, tmd.len().saturating_sub(0xB04))?;
    let count = be16(&tmd, 0x1DE)? as usize;
    need(count > 0 && id == &tmd[0x18C..0x194] && rows.len() == 0x30 * count, "title.tmd")?;
    need(sha256(&tmd[0x204..0xB04]) == tmd[0x1E4..0x204] && sha256(rows) == tmd[0x208..0x228], "empreintes de title.tmd")?;
    let parts: Vec<Row> = rows.chunks_exact(0x30).map(|r| Row {
        kind: u16::from_be_bytes([r[6], r[7]]), size: u64::from_be_bytes(r[8..16].try_into().unwrap()), hash: r[16..36].try_into().unwrap(),
    }).collect();
    let size = parts.iter().fold(0u64, |a, p| a.saturating_add(p.size));
    job.begin(2, size);

    let mut fst = vec![];
    let mut first = Plain::open(out, 0, &parts[0], &aes, job)?;
    loop {
        let b = first.next().map_err(|e| if e.contains("empreinte") { format!("{e}. La common key est peut-être fausse.") } else { e })?;
        if b.is_empty() { break; }
        fst.extend(b);
    }
    let table = 0x20 + 0x20 * be32(&fst, 8)? as usize;
    let n = be32(&fst, table + 8)? as usize;
    let names = table + 16 * n;
    let mut open = vec![(n, String::new())];
    let mut found: BTreeMap<usize, Vec<(u64, u64, String)>> = BTreeMap::new();
    for i in 1..n {
        let row = cut(&fst, table + 16 * i, 16)?;
        let (kind, a, b, part) = (be32(row, 0)?, be32(row, 4)?, be32(row, 8)?, be16(row, 14)? as usize);
        let s = names + (kind & 0xFF_FFFF) as usize;
        let name = cut(&fst, s, fst.len().saturating_sub(s))?.split(|&c| c == 0).next().unwrap_or(&[]);
        let name = std::str::from_utf8(name).map_err(|_| "Le paquet n'est pas bon : nom d'un fichier")?;
        while open.len() > 1 && open.last().unwrap().0 <= i { open.pop(); }
        let up = &open.last().unwrap().1;
        let path = if up.is_empty() { name.to_string() } else { format!("{up}/{name}") };
        if kind >> 24 & 1 == 1 { open.push((b as usize, path)); }
        else { need(part > 0 && part < count, "la liste des fichiers")?; found.entry(part).or_default().push(((a as u64) << 5, b as u64, path)); }
    }
    let list: Vec<(String, u64)> = { let mut l: Vec<_> = found.values().flatten().map(|(_, s, p)| (p.clone(), *s)).collect(); l.sort(); l };
    if let Some(folder) = folder {
        let mut real = vec![];
        walk(folder.into(), String::new(), 0, &mut real)?;
        let real: BTreeSet<&str> = real.iter().filter(|e| !e.dir).map(|e| e.rel.as_str()).collect();
        need(real == list.iter().map(|(p, _)| p.as_str()).collect(), "la liste des fichiers n'est pas celle du dossier")?;
    }
    for no in 1..count {
        let mut data = Plain::open(out, no, &parts[no], &aes, job)?;
        let (mut buf, mut start) = (vec![], 0u64);
        let mut files = found.remove(&no).unwrap_or_default();
        files.sort();
        for (mut pos, mut size, rel) in files {
            let mut original = match folder {
                Some(d) => {
                    let p = d.join(&rel);
                    let f = at(File::open(&p), &p)?;
                    need(at(f.metadata(), &p)?.len() == size, format!("taille de {rel}"))?;
                    Some(f)
                }
                None => None,
            };
            while size > 0 {
                if pos >= start + buf.len() as u64 {
                    start += buf.len() as u64;
                    buf = data.next()?;
                    need(!buf.is_empty(), format!("{rel} est coupé"))?;
                    continue;
                }
                need(pos >= start, format!("{rel} est mal placé"))?;
                let from = (pos - start) as usize;
                let piece = &buf[from..from + size.min((buf.len() - from) as u64) as usize];
                if let Some(f) = &mut original {
                    let mut real = vec![0; piece.len()];
                    f.read_exact(&mut real).map_err(|e| format!("{rel} : {e}"))?;
                    need(real == piece, format!("{rel} est différent"))?;
                }
                pos += piece.len() as u64;
                size -= piece.len() as u64;
            }
        }
        while !data.next()?.is_empty() {}
    }
    Ok(Report { title_id: u64::from_be_bytes(id.try_into().unwrap()), version: be16(&tmd, 0x1DC)?, parts: count, files: list.len(), size, list })
}
