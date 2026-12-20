fn main() {
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app_icon.ico");
        res.set("ProductName", "OpenStudio");
        res.set("FileDescription", "OpenStudio - local AI image studio");
        res.set("FileVersion", "1.9.3.0");
        res.set("ProductVersion", "1.9.3");
        res.set("CompanyName", "themdc (mdc385 · Xoventic)");
        res.set("LegalCopyright", "Copyright (c) 2026 themdc (mdc385 · Xoventic)");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon resource not embedded: {e}");
        }
    }
}

