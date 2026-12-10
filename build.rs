#[path = "build/locales.rs"]
mod locales;

fn main() {
    locales::compile();
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    println!("cargo:rerun-if-changed=assets/icons/icon.ico");
    let version_string = std::env::var("APP_VERSION")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    println!("cargo:rustc-env=RENDERER_TOOL_VERSION={version_string}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        compile_shaders();
        println!("cargo:rerun-if-changed=assets/windows/launcher.rc");
        println!("cargo:rerun-if-changed=assets/windows/app.manifest");
        let mut res = winres::WindowsResource::new();

        res.set_icon("assets/icons/icon.ico");
        res.set_manifest_file("assets/windows/app.manifest");
        res.append_rc_content(include_str!("assets/windows/launcher.rc"));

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

        res.compile().expect("无法编译并嵌入 Windows 程序资源");
    }
}

#[cfg(windows)]
fn compile_shaders() {
    use naga::{ShaderStage, back::spv, valid};
    use std::{fs, path::PathBuf, slice};
    use windows::{Win32::Graphics::Direct3D::Fxc::D3DCompile, core::PCSTR};

    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/shaders/triangles.hlsl");
    let source = include_bytes!("assets/shaders/triangles.hlsl");
    for (entry, profile, file) in [
        (c"vs_main", c"vs_3_0", "vs3.dxbc"),
        (c"ps_main", c"ps_3_0", "ps3.dxbc"),
        (c"vs_main", c"vs_4_0", "vs4.dxbc"),
        (c"ps_main", c"ps_4_0", "ps4.dxbc"),
        (c"vs_main", c"vs_5_0", "vs5.dxbc"),
        (c"ps_main", c"ps_5_0", "ps5.dxbc"),
        (c"ROOTSIG", c"rootsig_1_0", "root.dxbc"),
    ] {
        let (mut code, mut errors) = (None, None);
        let legacy = [
            windows::Win32::Graphics::Direct3D::D3D_SHADER_MACRO {
                Name: PCSTR(c"LEGACY".as_ptr().cast()),
                Definition: PCSTR(c"1".as_ptr().cast()),
            },
            Default::default(),
        ];
        unsafe {
            if let Err(error) = D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                PCSTR::null(),
                matches!(file, "vs3.dxbc" | "ps3.dxbc").then_some(legacy.as_ptr()),
                None,
                PCSTR(entry.as_ptr().cast()),
                PCSTR(profile.as_ptr().cast()),
                0,
                0,
                &mut code,
                Some(&mut errors),
            ) {
                let message = errors.map(|b| {
                    String::from_utf8_lossy(slice::from_raw_parts(
                        b.GetBufferPointer().cast(),
                        b.GetBufferSize(),
                    ))
                    .into_owned()
                });
                panic!(
                    "编译着色器 {file} 失败：{error}：{}",
                    message.unwrap_or_default()
                );
            }
            let blob = code.unwrap();
            fs::write(
                out.join(file),
                slice::from_raw_parts::<u8>(blob.GetBufferPointer().cast(), blob.GetBufferSize()),
            )
            .unwrap();
        }
    }

    println!("cargo:rerun-if-changed=assets/shaders/triangles.wgsl");
    let module =
        naga::front::wgsl::parse_str(include_str!("assets/shaders/triangles.wgsl")).unwrap();
    let info = valid::Validator::new(
        valid::ValidationFlags::all(),
        valid::Capabilities::IMMEDIATES,
    )
    .validate(&module)
    .unwrap();
    for (stage, entry) in [
        (ShaderStage::Vertex, "vs_main"),
        (ShaderStage::Fragment, "ps_main"),
    ] {
        let words = spv::write_vec(
            &module,
            &info,
            &spv::Options::default(),
            Some(&spv::PipelineOptions {
                shader_stage: stage,
                entry_point: entry.into(),
            }),
        )
        .unwrap();
        fs::write(
            out.join(format!("{entry}.spv")),
            words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
}
