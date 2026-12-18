fn main() {
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "NOTCHelemetry");
        res.set("CompanyName", "MarlGian");
        res.set(
            "FileDescription",
            "NOTCHelemetry - Windows desktop notch hardware monitor made by MarlGian",
        );
        res.set("LegalCopyright", "Copyright (c) MarlGian");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource failed: {e}");
        }
    }
}
