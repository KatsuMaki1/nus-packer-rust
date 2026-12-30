fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new().set_icon("assets/icon.ico").set("ProductName", "NUS Packer").compile().unwrap();
}
