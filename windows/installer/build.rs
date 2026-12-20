fn main() {
    let icon = "../studio/assets/app_icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=../../../dist/OpenStudio.exe");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        if std::path::Path::new(icon).exists() {
            res.set_icon(icon);
        }
        res.set("ProductName", "OpenStudio Setup");
        res.set("FileDescription", "OpenStudio installer and uninstaller");
        res.set("CompanyName", "themdc (mdc385 · Xoventic)");
        res.set("LegalCopyright", "Copyright (c) 2026 themdc (mdc385 · Xoventic)");
        res.set("FileVersion", "1.8.1.0");
        res.set("ProductVersion", "1.8.1");
        if let Err(e) = res.compile() {
            println!("cargo:warning=resource not embedded: {e}");
        }
    }
}
