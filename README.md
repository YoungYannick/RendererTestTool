# Renderer Test Tool（Rust）

一个 Windows 图形后端测试工具

## 环境

- Windows 10/11，Rust（MSVC 工具链）
- 需安装 Visual Studio C++ 生成工具与 Windows SDK（`build.rs` 用 `rc.exe` 把 `assets/icon.ico` 嵌入 exe）

## 运行

```powershell
cargo run
```

主窗口中选择图形 API、设置宽高、勾选「默认开启垂直同步」，点 `Launch Render` 打开测试窗口

可用后端：`DirectX 12`、`OpenGL`、`Vulkan`。不支持 D3D11（wgpu 无此后端）

测试窗口：

- 左上角 `VSync` 开关，运行中可随时切换垂直同步
- 显示实时 FPS 与窗口尺寸
- 垂直同步默认关闭（主窗口开关未勾选时）

## 命令行直接启动

```powershell
cargo run -- --render <d3d12|opengl|vulkan> --width 1024 --height 576 --vsync <0|1>
```

- `--width`：400–7680，默认 1024
- `--height`：300–4320，默认 576
- `--vsync`：0/1，默认 1

## 打包

一键产出「动态 CRT」「静态 CRT」两个版本（静态版免装 VC 运行库），并为每个版本额外生成一份 `-upx` 压缩副本（未检测到 upx 则跳过）：

```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

产物在 `dist\`：

- `RendererTestTool-x64-dynamic.exe` / `RendererTestTool-x64-dynamic-upx.exe`：动态 CRT（后者为 UPX 压缩版），目标机需 VC++ 运行库
- `RendererTestTool-x64-static.exe` / `RendererTestTool-x64-static-upx.exe`：静态 CRT（后者为 UPX 压缩版），免运行库、拷贝即用

单一版本也可手动构建：

```powershell
cargo build --release
```

## 结构

- `src/main.rs`：主窗口（egui）与命令行入口
- `src/renderer.rs`：基于 wgpu + winit 的渲染窗口
- `build.rs`：将 `assets/icon.ico` 嵌入 exe
