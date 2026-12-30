# NUS Packer (Rust)

Rend tes propres jeux Wii U installables, pour qu'ils aient leur place sur le menu Wii U. Réécriture en Rust de l'outil Python du même nom : mêmes paquets, octet pour octet, mais sans Python à installer.

1. **Nouveau jeu** : le nom et le `.rpx` suffisent. Dépose tes fichiers sur la fenêtre, chacun va dans la bonne case.
2. **Emballer** : choisis le dossier, donne la common key de ta Wii U (jamais enregistrée). Le paquet est relu et comparé à tes fichiers.
3. **Vérifier** : contrôle un paquet déjà fait.

Copie ensuite le paquet dans `sd:/install/` et installe-le avec WUP Installer GX2. La console doit avoir un custom firmware : le paquet n'est pas signé par Nintendo. Les mises à jour, DLC et titres système sont refusés, un mauvais titre système peut casser une console.

## Sans fenêtre

```
nus-packer-cli new MonJeu --rpx jeu.rpx --name "Mon jeu" --content fichiers --icon icone.png --tv tele.png
nus-packer-cli pack MonJeu MonJeu-paquet
nus-packer-cli check MonJeu-paquet MonJeu
```

## Compiler

`cargo build --release`, `cargo test --release`. Le résultat va dans `F:/Rust/nus-packer-build` (voir `.cargo/config.toml`).

La disposition d'un paquet suit [NUSPacker](https://github.com/Maschell/nuspacker) de Maschell.
