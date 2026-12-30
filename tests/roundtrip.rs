//! Fait un petit jeu, l'emballe, compare avec ce que donne l'outil Python d'origine, puis l'abîme pour voir que ça se remarque.
use nus_packer::{newgame::NewGame, pack::{check, key_of, pack, Job, Plan}};
use sha2::{Digest, Sha256};
use std::fs;

const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]; // inventée

#[test]
fn roundtrip() {
    let t = tempfile::tempdir().unwrap();
    let j = |p: &str| t.path().join(p);
    let mut rpx = b"\x7fELF\x01\x02\x01\xca\xfe".to_vec();
    rpx.resize(0x5C, 0);
    rpx[0x23] = 0x34; // table des sections
    rpx[0x2F] = 40;
    rpx[0x31] = 1;
    rpx[0x3B] = 6; // du code
    rpx.extend([7; 100]);
    fs::write(j("a.rpx"), &rpx).unwrap();
    fs::create_dir_all(j("files/Levels/deep")).unwrap();
    fs::create_dir_all(j("files/empty")).unwrap();
    for (n, size) in [("Zed.bin", 0xFC00 * 17 * 16 + 5), ("a.txt", 31), ("rien.dat", 0), ("Levels/deep/é.bin", 0xFC00)] {
        fs::write(j("files").join(n), (0..size).map(|i: usize| (i * 7 + i / 251) as u8).collect::<Vec<_>>()).unwrap();
    }
    let game = NewGame { name: "Tom & Jerry <3".into(), rpx: j("a.rpx"), content: Some(j("files")), ..Default::default() };
    let id = game.make(&j("game")).unwrap();
    assert!(game.make(&j("game")).is_err(), "dossier déjà utilisé");
    assert_eq!(Plan::new(&j("game")).unwrap().name, "Tom & Jerry <3");
    let job = Job::default();
    let (_, files) = pack(&j("game"), &j("out"), &KEY, Some([9; 16]), &job).unwrap();

    let mut h = Sha256::new();
    let mut names: Vec<_> = fs::read_dir(j("out")).unwrap().map(|e| e.unwrap().path()).filter(|p| !p.ends_with("title.tik")).collect();
    names.sort();
    for p in &names { h.update(fs::read(p).unwrap()); }
    assert_eq!(format!("{:x}", h.finalize()), "9043f10aacb00939b04e8b1966597087fc3974369bf64f94e96b2e225778306b", "différent de l'outil d'origine");

    let good = |key| check(&j("out"), Some(&j("game")), key, &job);
    let r = good(&KEY).unwrap();
    assert_eq!((r.files, r.title_id), (files, id));
    assert!(good(&[0; 16]).is_err(), "mauvaise clé");
    for n in ["00000000.app", "00000001.app", "00000008.app", "00000008.h3", "title.tmd"] {
        let mut b = fs::read(j("out").join(n)).unwrap();
        let i = b.len() / 2;
        b[i] ^= 1;
        fs::write(j("out").join(n), &b).unwrap();
        assert!(good(&KEY).is_err(), "un bit faux dans {n}");
        b[i] ^= 1;
        fs::write(j("out").join(n), &b).unwrap();
    }
    fs::write(j("game/content/a.txt"), [0; 31]).unwrap();
    assert!(good(&KEY).unwrap_err().contains("a.txt"), "fichier changé");
    assert!(check(&j("out"), None, &KEY, &job).is_ok());

    // Un arrêt ne laisse rien derrière lui.
    let stop = Job::default();
    stop.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(pack(&j("game"), &j("no"), &KEY, None, &stop).is_err());
    assert!(!j("no").exists() && !j("no.busy").exists());
    // Mises à jour, DLC et titres système sont refusés.
    let app = fs::read_to_string(j("game/code/app.xml")).unwrap();
    for bad in ["0005001010", "0005000E10", "0005000C10"] {
        fs::write(j("game/code/app.xml"), app.replace("0005000010", bad)).unwrap();
        assert!(pack(&j("game"), &j("no"), &KEY, None, &job).is_err());
    }
    assert!(key_of("12 34").is_err());
}
