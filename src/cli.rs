use crate::Backend;

pub(super) const VERSION: &str = env!("RENDERER_TOOL_VERSION");
const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 576;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Launcher,
    Help,
    Version,
    List,
    Smoke(Backend),
    Render {
        backend: Backend,
        width: u32,
        height: u32,
        vsync: bool,
    },
}

fn backends() -> String {
    Backend::ALL.map(Backend::argument).join(", ")
}

pub(super) fn help() -> String {
    format!(
        "\
RendererTestTool {VERSION} — Windows 图形后端测试工具
用于检测本机可用的图形 API、观察实时渲染，或在隐藏窗口中验证绘制是否成功

用法：RendererTestTool.exe [命令]
  （无参数）                打开图形启动器
  --help, -h                显示此帮助
  --version, --v, -V, -v    显示版本
  --list-backends           列出本机实际可用的后端，每行一个
  --render <后端> [选项]    打开交互式渲染窗口
  --smoke-test <后端>       在隐藏窗口中测试绘制、调整尺寸及切换垂直同步，输出 PASS 或 FAIL

后端：{}（gl 是 opengl 的别名）

--render 选项（也支持 --选项=值）：
  --width <整数>     窗口宽度，400–7680，默认 {DEFAULT_WIDTH}
  --height <整数>    窗口高度，300–4320，默认 {DEFAULT_HEIGHT}
  --vsync <0|1>      垂直同步：0 关闭（默认），1 开启

示例：
  RendererTestTool.exe --render d3d11 --width 1280 --height 720 --vsync 1
  RendererTestTool.exe --smoke-test d3d12

退出码：0 成功，1 运行失败，2 参数错误",
        backends()
    )
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

fn no_extra(mode: &str, args: &[String]) -> Result<(), String> {
    match args.first() {
        None => Ok(()),
        Some(arg) => Err(format!("{mode} 不接受额外参数：{arg}")),
    }
}

pub(super) fn parse(args: &[String]) -> Result<Command, String> {
    let Some((mode, rest)) = args.split_first() else {
        return Ok(Command::Launcher);
    };
    match mode.as_str() {
        "--help" | "-h" => no_extra(mode, rest).map(|()| Command::Help),
        "--version" | "--v" | "-V" | "-v" => no_extra(mode, rest).map(|()| Command::Version),
        "--list-backends" | "--render" | "--smoke-test" if matches!(rest, [s] if is_help(s)) => {
            Ok(Command::Help)
        }
        "--list-backends" => no_extra(mode, rest).map(|()| Command::List),
        "--render" | "--smoke-test" => {
            let (name, options) = rest
                .split_first()
                .ok_or_else(|| format!("{mode} 缺少后端名称。可选：{}", backends()))?;
            let backend = Backend::from_argument(name)
                .ok_or_else(|| format!("{mode} 不支持后端 {name}。可选：{}", backends()))?;
            if matches!(options, [s] if is_help(s)) {
                return Ok(Command::Help);
            }
            if mode == "--smoke-test" {
                return no_extra(mode, options).map(|()| Command::Smoke(backend));
            }
            let (mut width, mut height, mut vsync) = (None, None, None);
            let mut args = options.iter().map(String::as_str);
            while let Some(arg) = args.next() {
                let (name, inline) = arg
                    .split_once('=')
                    .map_or((arg, None), |(k, v)| (k, Some(v)));
                let (slot, min, max) = match name {
                    "--width" => (&mut width, 400, 7680),
                    "--height" => (&mut height, 300, 4320),
                    "--vsync" => (&mut vsync, 0, 1),
                    _ => return Err(format!("--render 不支持参数：{arg}")),
                };
                if slot.is_some() {
                    return Err(format!("{name} 重复指定"));
                }
                let value = inline
                    .or_else(|| args.next())
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| format!("{name} 缺少值，需要 {min} 到 {max} 之间的整数"))?;
                *slot = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|v| (min..=max).contains(v))
                        .ok_or_else(|| {
                            format!("{name} 的值 {value} 无效，需要 {min} 到 {max} 之间的整数")
                        })?,
                );
            }
            Ok(Command::Render {
                backend,
                width: width.unwrap_or(DEFAULT_WIDTH),
                height: height.unwrap_or(DEFAULT_HEIGHT),
                vsync: vsync.unwrap_or(0) != 0,
            })
        }
        other => Err(format!("未知命令：{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_keeps_defaults_and_accepts_explicit_options() {
        let parse_args =
            |args: &[&str]| parse(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(parse_args(&[]), Ok(Command::Launcher));
        assert_eq!(
            parse_args(&["--render", "d3d11"]),
            Ok(Command::Render {
                backend: Backend::D3d11,
                width: 1024,
                height: 576,
                vsync: false
            })
        );
        assert_eq!(
            parse_args(&[
                "--render",
                "GL",
                "--vsync=1",
                "--height",
                "720",
                "--width=1280"
            ]),
            Ok(Command::Render {
                backend: Backend::OpenGl,
                width: 1280,
                height: 720,
                vsync: true
            })
        );
    }
}
