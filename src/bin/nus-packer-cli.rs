//! NUS Packer sans fenêtre.
use nus_packer::{dashed, newgame::NewGame, pack, warning, Res};
use std::{path::{Path, PathBuf}, process::exit, sync::Arc, time::Duration};

const HELP: &str = "\
NUS Packer : rend tes propres jeux Wii U installables.

  nus-packer-cli new DOSSIER --rpx jeu.rpx --name \"Mon jeu\" [--publisher MOI] [--content DOSSIER]
                 [--icon PNG] [--tv PNG] [--gamepad PNG] [--logo PNG] [--sound WAV] [--title-id 00050000-1xxxxxxx]
  nus-packer-cli pack DOSSIER PAQUET [--key-file FICHIER] [--title-key HEX]
  nus-packer-cli check PAQUET [DOSSIER] [--key-file FICHIER]

Sans --key-file, la common key est demandée. Elle n'est jamais enregistrée.";

fn main() {
    if let Err(e) = run() { eprintln!("\nÇa n'a pas marché : {e}"); exit(1); }
}

fn key(file: Option<PathBuf>) -> Res<pack::Key> {
    pack::key_of(&match file {
        Some(p) => std::fs::read_to_string(&p).map_err(|e| format!("{} : {e}", p.display()))?,
        None => rpassword::prompt_password("Common key de ta Wii U (cachée, pas enregistrée) : ").map_err(|e| e.to_string())?,
    })
}

/// Lance un travail en montrant son avancement.
fn follow<T: Send + 'static>(work: impl FnOnce(&pack::Job) -> Res<T> + Send + 'static) -> Res<T> {
    let job = Arc::new(pack::Job::default());
    let t = { let job = job.clone(); std::thread::spawn(move || work(&job)) };
    while !t.is_finished() {
        let what = ["Préparation", "Chiffrement", "Relecture"][job.phase.load(std::sync::atomic::Ordering::Relaxed) as usize];
        eprint!("\r{what} {:3.0} %   ", job.fraction() * 100.0);
        std::thread::sleep(Duration::from_millis(50));
    }
    eprint!("\r{:30}\r", "");
    t.join().map_err(|_| "erreur interne".to_string())?
}

fn run() -> Res<()> {
    let (mut free, mut opts) = (vec![], std::collections::HashMap::new());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.strip_prefix("--") {
            Some("help") => { println!("{HELP}"); return Ok(()); }
            Some(n) => { let v = args.next().ok_or(format!("il manque une valeur après {a}"))?; opts.insert(n.to_string(), v); }
            None => free.push(a),
        }
    }
    let mut opt = |n: &str| opts.remove(n);
    let free: Vec<&str> = free.iter().map(String::as_str).collect();
    let done = match free[..] {
        ["new", folder] => {
            let game = NewGame {
                name: opt("name").ok_or("il manque --name")?, rpx: opt("rpx").ok_or("il manque --rpx")?.into(), publisher: opt("publisher").unwrap_or_default(),
                content: opt("content").map(Into::into), icon: opt("icon").map(Into::into), tv: opt("tv").map(Into::into),
                gamepad: opt("gamepad").map(Into::into), logo: opt("logo").map(Into::into), sound: opt("sound").map(Into::into), title_id: opt("title-id"),
            };
            unknown(&opts)?;
            let t = game.make(Path::new(folder))?;
            if let Some(w) = warning(t) { eprintln!("Attention : {w}"); }
            format!("Dossier fait : {folder}\nTitle ID {}", dashed(t))
        }
        ["pack", folder, out] => {
            let (file, title_key) = (opt("key-file"), opt("title-key").map(|k| pack::key_of(&k)).transpose()?);
            unknown(&opts)?;
            let (folder, out) = (PathBuf::from(folder), PathBuf::from(out));
            if let Some(w) = warning(pack::Plan::new(&folder)?.info.title_id) { eprintln!("Attention : {w}"); }
            let key = key(file.map(Into::into))?;
            let shown = out.display().to_string();
            let (size, files) = follow(move |job| pack::pack(&folder, &out, &key, title_key, job))?;
            format!("Fait et vérifié : {files} fichiers, {:.1} Mo.\n{shown}\nCopie ce dossier dans sd:/install/ et installe-le avec WUP Installer GX2.", size as f64 / 1e6)
        }
        ["check", package, ..] if free.len() <= 3 => {
            let file = opt("key-file");
            unknown(&opts)?;
            let (package, folder) = (PathBuf::from(package), free.get(2).map(PathBuf::from));
            let key = key(file.map(Into::into))?;
            let r = follow(move |job| pack::check(&package, folder.as_deref(), &key, job))?;
            format!("Le paquet est bon : {} v{}, {} fichiers, {} parties.", dashed(r.title_id), r.version, r.files, r.parts)
        }
        _ => { println!("{HELP}"); exit(2) }
    };
    println!("{done}");
    Ok(())
}

fn unknown(opts: &std::collections::HashMap<String, String>) -> Res<()> {
    opts.keys().next().map_or(Ok(()), |n| Err(format!("option inconnue : --{n}")))
}
