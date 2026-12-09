# Renderer Test Tool（Rust）

一个 Windows 10/11 图形测试工具

Direct3D 9/10/11/12 各用对应的系统运行库，优先使用硬件；OpenGL 使用 WGL，Vulkan 使用 `ash` 和 Win32 表面。`software` 在 CPU 上绘制，再通过 Windows GDI 显示，不创建 GPU 设备。各后端独立，不相互回退


## 运行
### 命令行参数

| 参数 | 说明 |
| --- | --- |
| `--render <后端>` | 直接渲染。可选 `d3d9`、`d3d10`、`d3d11`、`d3d12`、`opengl`（或 `gl`）、`vulkan`、`software` |
| `--width`、`--height` | 默认 1024 × 576；宽 400–7680，高 300–4320 |
| `--vsync` | `0` 关闭，`1` 开启；命令行默认开启，主窗口默认关闭 |
| `--list-backends` | 每行输出一个通过探测的后端，失败原因写入标准错误 |
| `--smoke-test <后端>` | 在隐藏窗口绘制三角形，调整尺寸后绘制高细节 `Globe map3`，覆盖顶点缓冲扩容和 VSync 切换；失败返回非零退出码 |

```powershell
# 打包版：在 exe 所在目录运行，按实际文件名替换 RendererTestTool.exe
.\RendererTestTool.exe --render d3d11 --width 1024 --height 576 --vsync 0
.\RendererTestTool.exe --render software --width 1024 --height 576 --vsync 0

# 源码版：在项目根目录运行，只有 Cargo 需要单独的 -- 分隔参数
cargo run -- --render d3d11 --width 1024 --height 576 --vsync 0
```

渲染中可切换 VSync：`software` 开启时等待 Windows 桌面合成器；无法等待或 WGL 不支持切换时显示 `VSync Driver`。Vulkan 仅支持 FIFO 时保持开启


## 构建、打包与测试

源码构建需要 Rust MSVC、Visual Studio C++ 生成工具和 Windows SDK（含 `rc.exe`）。着色器在构建时编译并嵌入 exe。无需 Vulkan SDK；运行 Vulkan 后端需要显卡驱动提供运行库

```powershell
cargo build --release                                 # 输出 target\release\RendererTestTool.exe
powershell -ExecutionPolicy Bypass -File .\build.ps1  # 打包到 dist\
cargo test                                            # 常规回归测试
cargo test --release measure_launcher_discovery -- --ignored --nocapture # 单独测量窗口就绪、首项可用和整轮识别耗时
cargo test --release -- --include-ignored --nocapture # 对本机可用后端做完整场景测试，需图形驱动
```

x64 打包产物：`RendererTestTool-x64-dynamic.exe` 需安装 VC++ 运行库，`RendererTestTool-x64-static.exe` 免装。检测到 UPX 时，两者各额外生成一份 `-upx.exe` 压缩版


## 结构

```text
RendererTestTool/
├── .github/workflows/
│   └── release.yml              # 推送版本标签时构建并发布 Windows 程序
├── assets/
│   ├── icons/
│   │   └── icon.ico             # 程序和窗口图标
│   ├── maps/
│   │   ├── map1.json            # 第一种地球视图的地图轮廓
│   │   ├── map2.json            # 第二种地球视图的地图轮廓
│   │   └── map3.json            # 第三种地球视图的高细节轮廓
│   ├── shaders/
│   │   ├── triangles.hlsl       # Direct3D 10/11/12 着色器和 D3D12 根签名
│   │   └── triangles.wgsl       # 构建时编译为 Vulkan SPIR-V 的着色器
│   └── windows/
│       ├── app.manifest         # 启用原生控件样式和逐显示器 DPI 感知
│       └── launcher.rc          # 主窗口的 Win32 对话框布局
├── src/
│   ├── launcher/
│   │   └── fields.rs            # 主窗口输入框和下拉列表的尺寸与文字对齐
│   ├── native/
│   │   ├── mod.rs               # 创建渲染后端并探测可用的图形 API
│   │   ├── d3d9.rs              # Direct3D 9 渲染后端
│   │   ├── d3d10.rs             # Direct3D 10 渲染后端
│   │   ├── d3d11.rs             # Direct3D 11 渲染后端
│   │   ├── d3d12.rs             # Direct3D 12 渲染后端
│   │   ├── dxgi.rs              # DXGI 适配器选择和交换链配置
│   │   ├── opengl.rs            # 基于 WGL 的 OpenGL 渲染后端
│   │   ├── software.rs          # CPU 三角形光栅化和 GDI 显示
│   │   └── vulkan.rs            # 基于 ash 的 Vulkan 渲染后端
│   ├── main.rs                  # 程序入口和命令行参数解析
│   ├── launcher.rs              # 主窗口交互、主题和后端列表刷新
│   ├── placement.rs             # 分配和回收渲染窗口的初始位置
│   ├── renderer.rs              # 渲染窗口的事件、输入和绘制循环
│   ├── scene.rs                 # 场景几何、地球轮廓和交互控件
│   └── ui_font.rs               # 系统字体度量和抗锯齿字形绘制
├── tests/
│   ├── launcher/
│   │   └── visual_tests.rs      # 主窗口布局、控件交互和主题预览测试
│   ├── native/
│   │   └── software.rs          # 软件渲染像素、地图和呈现测试
│   ├── support/
│   │   └── preview.rs           # 按需保存测试生成的预览图
│   └── native_cli.rs            # 命令行行为和渲染后端冒烟测试
├── .gitignore                   # 排除构建产物和本地文件
├── build.ps1                    # 打包动态和静态 CRT 版本
├── build.rs                     # 编译着色器并嵌入 Windows 资源
├── Cargo.lock                   # 锁定依赖版本
├── Cargo.toml                   # 项目配置和依赖声明
└── README.md                    # 构建、使用和项目结构说明
```
