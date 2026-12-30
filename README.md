# NUS Packer (Rust)

Makes your own Wii U games installable, so they get their place on the Wii U Menu. A Rust rewrite of the Python tool of the same name: same packages, byte for byte, but with no Python to install.

The window is in French for now. It has three pages:

1. **Nouveau jeu** (new game): the name and the `.rpx` are enough. Drop your files on the window, and each one goes to the right field.
2. **Emballer** (pack): choose the folder and enter your Wii U's common key (never saved). The package is read back and compared with your files.
3. **Vérifier** (verify): checks a package that is already made.

Then copy the package to `sd:/install/` and install it with WUP Installer GX2. The console needs custom firmware, because the package is not signed by Nintendo. Updates, DLC and system titles are refused: a wrong system title can break a console.

## Without the window

```
nus-packer-cli new MyGame --rpx game.rpx --name "My game" --content files --icon icon.png --tv tv.png
nus-packer-cli pack MyGame MyGame-package
nus-packer-cli check MyGame-package MyGame
```

## Building

`cargo build --release`, `cargo test --release`. The result goes to `F:/Rust/nus-packer-build` (see `.cargo/config.toml`).

The package layout follows [NUSPacker](https://github.com/Maschell/nuspacker) by Maschell.
