//! Moteur de NUS Packer : `newgame` fabrique le dossier d'un jeu, `pack` en fait un paquet installable.
pub mod newgame;
pub mod pack;

pub type Res<T> = Result<T, String>;

/// Ajoute le chemin concerné à une erreur de fichier.
pub(crate) fn at<T>(r: std::io::Result<T>, path: &std::path::Path) -> Res<T> {
    r.map_err(|e| format!("{} : {e}", path.display()))
}

/// Nom utilisable pour un dossier.
pub fn safe_name(name: &str) -> String {
    let s: String = name.chars().filter(|&c| !"<>:\"/\\|?*".contains(c) && c > '\u{1f}').collect();
    let s = s.trim_matches([' ', '.']);
    if s.is_empty() { "Jeu".into() } else { s.into() }
}

pub fn dashed(title_id: u64) -> String {
    format!("{:08X}-{:08X}", title_id >> 32, title_id as u32)
}

/// Les numéros des jeux de l'eShop.
pub fn shop_number(title_id: u64) -> bool {
    (0x1010_0000..0x1030_0000).contains(&(title_id as u32))
}

pub fn warning(title_id: u64) -> Option<String> {
    shop_number(title_id).then(|| format!(
        "Le title ID {} est dans la plage des vrais jeux. Si tu as le jeu qui porte ce numéro, installer celui-ci le remplace.",
        dashed(title_id)
    ))
}
