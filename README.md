# Renderer Test Tool（图形后端测试工具）

一个 Windows 10/11 图形后端测试工具

Direct3D 9/10/11/12、OpenGL 和 Vulkan 使用显卡渲染，`software` 使用 CPU

## 运行

解压 ZIP，双击 `RendererTestTool.exe`，选择显卡和图形后端，点击“启动渲染”，在渲染窗口按 `F11` 进入当前显示器的全屏，再按一次恢复窗口

### 命令行参数

`RendererTestTool.exe [--lang <语言>] [命令 [选项]]` 带值的选项也可写成 `--名称=值`

| 全局选项          | 说明                                                                                       |
|---------------|------------------------------------------------------------------------------------------|
| `--lang <语言>` | 终端和界面语言，可放在命令前后 `auto`（默认）跟随 Windows，未匹配时使用英文；也可指定 `zh-CN`（`zh`）、`zh-TW` 或 `en-US`（`en`） |

| 命令及其选项                        | 说明                                                                                 |
|-------------------------------|------------------------------------------------------------------------------------|
| 无命令                           | 打开图形启动器                                                                            |
| `--help`、`-h`                 | 显示完整用法                                                                             |
| `--version`、`--v`、`-V`、`-v`   | 显示程序版本                                                                             |
| `--list-gpus`                 | 列出显卡序号、Windows LUID 和名称，以制表符分隔                                                     |
| `--list-backends`             | 按显卡列出实测可用的后端；`software` 单列在 CPU 下                                                  |
| &emsp;&emsp;`--gpu <显卡>`      | 只输出可用的后端标识，每行一个，便于脚本读取                                                             |
| `--render <后端>`               | 打开交互式渲染窗口                                                                          |
| &emsp;&emsp;`--gpu <显卡>`      | 选择渲染用的显卡，默认 `auto`                                                                 |
| &emsp;&emsp;`--width <整数>`    | 窗口宽度：400–7680，默认 1024                                                              |
| &emsp;&emsp;`--height <整数>`   | 窗口高度：300–4320，默认 576                                                               |
| &emsp;&emsp;`--vsync <值>`     | 垂直同步：`0` 关闭（默认），`1` 开启                                                             |
| &emsp;&emsp;`--aa <值>`        | 线条抗锯齿：`1` 开启（默认），`0` 关闭                                                            |
| `--smoke-test <后端>`           | 在隐藏窗口测试绘制、调整尺寸和切换垂直同步，输出 `PASS` 或 `FAIL`                                           |
| &emsp;&emsp;`--profile <测试项>` | 默认 `basic`，适用于所有后端，OpenGL 还可选 `core-3.3`、`core-4.6`；Vulkan 还可选 `dynamic-rendering` |
| &emsp;&emsp;`--gpu <显卡>`      | 选择要测试的显卡，默认 `auto`                                                                 |

`<后端>`：`d3d9`、`d3d10`、`d3d11`、`d3d12`、`opengl`（或 `gl`）、`vulkan`、`software`（CPU）

`<显卡>`：`--list-gpus` 列出的序号或完整 `luid:…`，或 `auto`（由后端自动选卡）

退出码：`0` 成功，`1` 运行失败，`2` 参数错误

### 运行示例

```powershell
# 打包版
.\RendererTestTool.exe --help
.\RendererTestTool.exe --v
.\RendererTestTool.exe --list-gpus
.\RendererTestTool.exe --list-backends
.\RendererTestTool.exe --list-backends --gpu 0

.\RendererTestTool.exe --render d3d11
.\RendererTestTool.exe --render d3d11 --gpu 0
.\RendererTestTool.exe --render software --width 1024 --height 576 --vsync 0

.\RendererTestTool.exe --smoke-test d3d12
.\RendererTestTool.exe --smoke-test vulkan --gpu 1
.\RendererTestTool.exe --smoke-test opengl --profile core-3.3 --gpu 0
.\RendererTestTool.exe --smoke-test opengl --profile core-4.6 --gpu 0
.\RendererTestTool.exe --smoke-test vulkan --profile dynamic-rendering --gpu 1

.\RendererTestTool.exe --lang en
.\RendererTestTool.exe --lang zh-TW
.\RendererTestTool.exe --render d3d11 --lang en
.\RendererTestTool.exe --lang en --help

# 源码版
cargo run -- --render d3d11 --width 1024 --height 576 --vsync 0
```

### OpenGL 和 Vulkan 的测试范围

| 后端     | `basic`（默认）               | 可选测试项                                                                 |
|--------|---------------------------|-----------------------------------------------------------------------|
| OpenGL | WGL 传统上下文，使用 GLSL 1.20 绘制 | `core-3.3`、`core-4.6`：创建并核对 Core 上下文，使用对应着色器和 VAO/VBO 绘制              |
| Vulkan | 使用交换链和传统 Render Pass 绘制   | `dynamic-rendering`：使用 Vulkan 1.3 核心命令或 `VK_KHR_dynamic_rendering` 绘制 |

`--list-backends` 只检查基础绘制，冒烟测试分别报告驱动提供的 API 版本和实测路径；`PASS` 只表示所选测试项通过

### 多显卡选择

主窗口按所选显卡列出可用后端；渲染窗口标题和终端显示实际使用的显卡，相同型号可用 LUID 区分，指定显卡不可用或无法核对时会报错，不会换卡

### 测试图形的线段与顶点

几何顶点按线段端点的坐标去重，每条线段用两个三角形绘制，提交 6 个顶点；表中不计文字和控件

| 图形     | 类型 |     线段数 |   几何顶点数 |   每帧提交顶点数 |
|--------|:--:|--------:|--------:|----------:|
| 三角形    | 2D |       3 |       3 |        18 |
| 正方形    | 2D |       4 |       4 |        24 |
| 正五边形   | 2D |       5 |       5 |        30 |
| 正六边形   | 2D |       6 |       6 |        36 |
| 五角星    | 2D |      10 |      10 |        60 |
| 正四面体   | 3D |       6 |       4 |        36 |
| 立方体    | 3D |      12 |       8 |        72 |
| 正八面体   | 3D |      12 |       6 |        72 |
| 正十二面体  | 3D |      30 |      20 |       180 |
| 正二十面体  | 3D |      30 |      12 |       180 |
| 一级细分球  | 3D |     120 |      42 |       720 |
| 二级细分球  | 3D |     480 |     162 |     2,880 |
| 地球地图 1 | 3D |   3,275 |   2,426 |    19,650 |
| 地球地图 2 | 3D |  19,351 |  16,107 |   116,106 |
| 地球地图 3 | 3D |  45,598 |  39,561 |   273,588 |
| 地球地图 4 | 3D | 543,149 | 474,813 | 3,258,894 |

四张地球地图的线段数均含 744 段经纬线；相邻地区共用的边界按实际绘制次数计数

## 构建、打包与测试

源码构建需要 Rust MSVC、Visual Studio C++ 生成工具和 Windows SDK（含 `rc.exe`），无需 Vulkan SDK

```powershell
cargo build --release                                 # 输出 target\release\RendererTestTool.exe
powershell -ExecutionPolicy Bypass -File .\build.ps1  # 打包到 dist\
cargo test                                            # 常规测试
cargo test --release measure_launcher_discovery -- --ignored --nocapture  # 测量启动和后端识别耗时
cargo test -- --include-ignored --test-threads=1 --nocapture              # 串行运行含显卡和窗口的测试
```

打包生成两个带版本号的 ZIP：`static` 版免装 VC++ 运行库，`dynamic` 版需要该运行库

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
│   │   ├── map3.json            # 第三种地球视图的高细节轮廓
│   │   └── map4.json            # 第四种地球视图的精细国界与海岸轮廓
│   ├── shaders/
│   │   ├── triangles.hlsl       # Direct3D 9/10/11/12 着色器和 D3D12 根签名
│   │   ├── triangles.vert       # OpenGL 顶点着色器
│   │   ├── triangles.frag       # OpenGL 片段着色器
│   │   └── triangles.wgsl       # 构建时编译为 Vulkan SPIR-V 的着色器
│   └── windows/
│       ├── app.manifest         # 启用原生控件样式和逐显示器 DPI 感知
│       └── launcher.rc          # 主窗口的 Win32 对话框布局
├── build/
│   └── locales.rs               # 校验语言包，在构建时生成语言列表和内嵌词典
├── src/
│   ├── cli/
│   │   └── backend_list.rs      # 在终端按设备显示后端，或输出脚本可读的后端标识
│   ├── launcher/
│   │   └── fields.rs            # 主窗口输入框和下拉列表的尺寸与文字对齐
│   ├── native/
│   │   ├── opengl/
│   │   │   ├── modern.rs        # 创建并验证 WGL Core 上下文，管理 VAO 和 VBO
│   │   │   └── program.rs       # 编译兼容或 Core 着色器，传入相机参数
│   │   ├── vulkan/
│   │   │   └── dynamic.rs       # 核对动态渲染能力，调用核心或 KHR 命令并转换图像布局
│   │   ├── mod.rs               # 创建渲染后端并探测可用的图形 API
│   │   ├── d3d9.rs              # Direct3D 9 渲染后端
│   │   ├── d3d10.rs             # Direct3D 10 渲染后端
│   │   ├── d3d11.rs             # Direct3D 11 渲染后端
│   │   ├── d3d12.rs             # Direct3D 12 渲染后端
│   │   ├── dxgi.rs              # 枚举硬件显卡，核对 Windows LUID，配置交换链
│   │   ├── geometry.rs          # 硬件与软件后端共享的原始顶点、相机与视口数据
│   │   ├── opengl.rs            # 基于 WGL 的 OpenGL 渲染后端
│   │   ├── software.rs          # CPU 三角形光栅化和 GDI 显示
│   │   └── vulkan.rs            # 基于 ash 的 Vulkan 渲染后端
│   ├── renderer/
│   │   ├── globe.rs             # 地球滚轮缩放、鼠标定位和球面拖动
│   │   └── motion.rs            # 渲染窗口的图形切换与视角重置动画
│   ├── main.rs                  # 程序入口和命令执行
│   ├── cli.rs                   # 命令行参数解析、帮助与版本
│   ├── i18n.rs                  # 识别系统显示语言，匹配语言包并记录当前进程的选择
│   ├── language_windows.rs      # 将启动器的语言选择同步到独立的渲染进程
│   ├── terminal.rs              # 双击启动时释放旧版 Windows 分配的独立控制台
│   ├── launcher.rs              # 主窗口、显卡与语言下拉菜单、主题和后台后端探测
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
