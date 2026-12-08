fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();

        res.set_icon("assets/icon.ico");

        let version_string = std::env::var("APP_VERSION")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.1".to_owned())
            });

        let mut parts = [0_u16; 4];
        for (index, piece) in version_string.split('.').take(4).enumerate() {
            parts[index] = piece.trim().parse::<u16>().unwrap_or(0);
        }
        let packed_version = ((parts[0] as u64) << 48)
            | ((parts[1] as u64) << 32)
            | ((parts[2] as u64) << 16)
            | (parts[3] as u64);

        res.set_version_info(winres::VersionInfo::FILEVERSION, packed_version);
        res.set_version_info(winres::VersionInfo::PRODUCTVERSION, packed_version);

        res.set("CompanyName", "Yannick Young");
        res.set("FileDescription", "Renderer Test Tool");
        res.set("FileVersion", version_string.as_str());
        res.set("ProductVersion", version_string.as_str());
        res.set("ProductName", "Renderer Test Tool");
        res.set("InternalName", "RendererTestTool");
        res.set("OriginalFilename", "RendererTestTool.exe");
        res.set("LegalCopyright", "Copyright (C) 2026 Yannick Young");
        res.set("Comments", "一个 Windows 图形后端测试工具");

        res.compile().expect("无法将 icon.ico 嵌入 EXE");
    }
}