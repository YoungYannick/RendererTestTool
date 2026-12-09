# Renderer Test Tool（图形后端测试工具）

一个 Windows 10/11 图形测试工具

Direct3D 9/10/11/12 各用对应的系统运行库，优先使用硬件；OpenGL 使用 WGL，Vulkan 使用 `ash` 和 Win32 表面。`software` 在 CPU 上绘制，再通过 Windows GDI 显示，不创建 GPU 设备。各后端独立，不相互回退


## 运行

### 命令行参数

| 参数                          | 说明                                                                                                                   |
|-----------------------------|----------------------------------------------------------------------------------------------------------------------|
| 无参数                         | 打开图形启动器                                                                                                              |
| `--lang <语言>`               | 设置终端和窗口语言。`auto`（默认）跟随 Windows 显示语言；`zh-CN`（或 `zh`）为简体中文，`zh-TW` 为繁体中文，`en-US`（或 `en`）为英文。可放在命令前后，也支持 `--lang=zh-TW` |
| `--help`、`-h`               | 输出工具用途、所有参数、支持的后端和示例；也可用 `--render --help`                                                                           |
| `--version`、`--v`、`-V`、`-v` | 输出程序版本，与该 exe 的产品版本一致                                                                                                |
| `--render <后端>`             | 直接渲染。可选 `d3d9`、`d3d10`、`d3d11`、`d3d12`、`opengl`（或 `gl`）、`vulkan`、`software`                                          |
| `--width`、`--height`        | 默认 1024 × 576；宽 400–7680，高 300–4320                                                                                  |
| `--vsync`                   | `0` 关闭，`1` 开启；命令行和主窗口均默认关闭                                                                                           |
| `--list-backends`           | 每行输出一个通过探测的后端，失败原因写入标准错误                                                                                             |
| `--smoke-test <后端>`         | 在隐藏窗口绘制三角形，调整尺寸后绘制高细节的“地球地图 3”并切换垂直同步。开始时显示后端，通过时输出 `PASS` 和耗时，失败时向标准错误输出 `FAIL` 和原因                                 |

自动识别和 `--lang` 使用同一套语言匹配规则。系统显示语言没有匹配的语言包时使用英文

```powershell
# 打包版：解压 ZIP 后，在解压目录运行
.\RendererTestTool.exe --help
.\RendererTestTool.exe --v
.\RendererTestTool.exe --render d3d11
.\RendererTestTool.exe --render software --width 1024 --height 576 --vsync 0
.\RendererTestTool.exe --smoke-test d3d12
.\RendererTestTool.exe --lang en                     # 直接打开英文启动器
.\RendererTestTool.exe --lang zh-TW                  # 直接打开繁体中文启动器
.\RendererTestTool.exe --render d3d11 --lang en      # 英文终端提示和渲染窗口
.\RendererTestTool.exe --lang en --help              # 英文帮助

# 源码版
cargo run -- --render d3d11 --width 1024 --height 576 --vsync 0
```

`--width`、`--height` 和 `--vsync` 只用于 `--render`，支持 `--width 1280` 或 `--width=1280` 两种写法。未知参数、缺少值、重复选项或数值越界都会报错

退出码：`0` 成功，`1` 运行失败，`2` 参数错误


## 构建、打包与测试

源码构建需要 Rust MSVC、Visual Studio C++ 生成工具和 Windows SDK（含 `rc.exe`）。着色器在构建时编译并嵌入 exe。无需 Vulkan SDK；运行 Vulkan 后端需要显卡驱动提供运行库

```powershell
cargo build --release                                 # 输出 target\release\RendererTestTool.exe
powershell -ExecutionPolicy Bypass -File .\build.ps1  # 打包到 dist\
cargo test                                            # 常规回归测试
cargo test --release measure_launcher_discovery -- --ignored --nocapture # 单独测量窗口就绪、首项可用和整轮识别耗时
cargo test --release -- --include-ignored --nocapture # 对本机可用后端做完整场景测试，需图形驱动
```

构建和发布只生成两个带版本号的 ZIP：`dynamic` 版需要安装 VC++ 运行库，`static` 版免装


## 结构

```text
RendererTestTool/
├── .github/workflows/
│   └── release.yml              # 推送版本标签时构建并发布 Windows 程序
├── assets/
│   ├── icons/
│   │   └── icon.ico             # 程序和窗口图标
│   ├── locales/
│   │   ├── en-US.toml           # 英文词典，也是未匹配到显示语言时的默认词典
│   │   ├── zh-CN.toml           # 简体中文词典及其语言别名
│   │   └── zh-TW.toml           # 繁体中文词典，供台湾、香港、澳门的中文共用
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
├── build/
│   └── locales.rs               # 校验语言包，在构建时生成语言列表和内嵌词典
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
│   ├── main.rs                  # 程序入口和命令执行
│   ├── cli.rs                   # 命令行参数解析、帮助与版本
│   ├── i18n.rs                  # 识别系统显示语言，匹配语言包并记录当前进程的选择
│   ├── language_windows.rs      # 将启动器的语言选择同步到独立的渲染进程
│   ├── terminal.rs              # 双击启动时释放旧版 Windows 分配的独立控制台
│   ├── launcher.rs              # 主窗口交互、语言下拉菜单、主题和后端列表刷新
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
│   ├── live_language.rs         # 在独立 Windows 桌面验证启动器和渲染窗口实时切换语言
│   └── native_cli.rs            # 命令行参数、多语言输出和渲染后端冒烟测试
├── .gitignore                   # 排除构建产物和本地文件
├── build.ps1                    # 打包动态和静态 CRT 版本
├── build.rs                     # 构建入口：生成词典、编译着色器并嵌入 Windows 资源
├── Cargo.lock                   # 锁定依赖版本
├── Cargo.toml                   # 项目配置和依赖声明
└── README.md                    # 构建、使用和项目结构说明
```
