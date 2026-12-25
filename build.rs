fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "RemoteDeck");
        res.set("FileDescription", "RemoteDeck - Wireless PC Control Deck");
        res.set("OriginalFilename", "RemoteDeck.exe");
        res.set("InternalName", "RemoteDeck");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Could not embed Windows icon/metadata: {e}");
        }
    }
}
