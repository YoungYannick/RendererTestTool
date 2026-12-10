#![cfg(windows)]

use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_RendererTestTool"))
        .args(args)
        .output()
        .expect("无法启动 RendererTestTool")
}

#[test]
fn interactive_cmd_waits_for_output_and_receives_the_exit_code() {
    let exe = Path::new(env!("CARGO_BIN_EXE_RendererTestTool"));
    // 逐行向交互式 CMD 输入命令；使用 /c 或批处理文件时，即使是图形程序也可能被等待
    let mut cmd = Command::new("cmd.exe")
        .args(["/d", "/q", "/e:on"])
        .current_dir(exe.parent().unwrap())
        .env("PROMPT", "RTT$G")
        .env_remove("ERRORLEVEL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    cmd.stdin.take().unwrap().write_all(
        b".\\RendererTestTool.exe -v\r\n.\\RendererTestTool.exe --unknown\r\nexit %errorlevel%\r\n",
    ).unwrap();
    let output = cmd.wait_with_output().unwrap();
    let transcript = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        transcript.split("RTT>").nth(1).map(str::trim),
        Some(concat!("RendererTestTool ", env!("RENDERER_TOOL_VERSION"))),
        "{transcript}"
    );
    assert_eq!(output.status.code(), Some(2), "{transcript}");
}

#[test]
fn help_and_version_are_available_without_a_render_window() {
    let help = run(&["--help", "--lang=zh"]);
    assert!(help.status.success() && help.stderr.is_empty());
    let text = std::str::from_utf8(&help.stdout).unwrap();
    for word in [
        "--render",
        "--smoke-test",
        "--profile",
        "core-3.3",
        "core-4.6",
        "dynamic-rendering",
        "--list-backends",
        "--list-gpus",
        "--gpu",
        "--width",
        "--height",
        "--vsync",
        "--aa",
        "--lang",
        "--version",
        "--v",
        "d3d12",
        "vulkan",
        "software",
        "图形",
    ] {
        assert!(text.contains(word), "帮助中缺少：{word}");
    }
    let nested = run(&["--render", "--help", "--lang=zh"]);
    assert!(nested.status.success());
    assert_eq!(nested.stdout, help.stdout);
    for alias in ["--version", "--v", "-v", "-V"] {
        let version = run(&[alias]);
        assert!(version.status.success() && version.stderr.is_empty());
        assert_eq!(
            std::str::from_utf8(&version.stdout).unwrap().trim(),
            concat!("RendererTestTool ", env!("RENDERER_TOOL_VERSION"))
        );
    }
}

#[test]
fn invalid_arguments_explain_the_problem_on_stderr() {
    for (args, offending) in [
        (&["--smoke-test", "unknown"][..], "unknown"),
        (&["--rennder"], "--rennder"),
        (&["--render"], "后端"),
        (&["--render", "d3d11", "--widht", "1024"], "--widht"),
        (&["--render", "d3d11", "--width"], "--width"),
        (&["--render", "d3d11", "--height", "299"], "299"),
        (&["--render", "d3d11", "--vsync", "2"], "--vsync"),
        (&["--render", "d3d11", "--aa", "2"], "--aa"),
        (&["--smoke-test", "software", "--aa", "0"], "--aa"),
        (&["--render", "d3d11", "--width=640", "--width=800"], "重复"),
        (&["--smoke-test", "software", "--vsync", "1"], "--vsync"),
        (&["--smoke-test", "opengl", "--profile"], "core-3.3"),
        (
            &["--smoke-test", "opengl", "--profile=core-4.5"],
            "core-4.5",
        ),
        (
            &["--smoke-test", "opengl", "--profile=dynamic-rendering"],
            "dynamic-rendering",
        ),
        (
            &["--smoke-test", "vulkan", "--profile=core-3.3"],
            "core-3.3",
        ),
        (
            &["--smoke-test", "d3d12", "--profile", "core-4.6"],
            "core-4.6",
        ),
        (
            &[
                "--smoke-test",
                "vulkan",
                "--profile=basic",
                "--profile=basic",
            ],
            "重复",
        ),
        (
            &["--render", "vulkan", "--profile=dynamic-rendering"],
            "--profile",
        ),
        (&["--list-backends", "--profile=basic"], "--profile"),
        (&["--list-backends", "extra"], "extra"),
        (&["--list-backends", "--gpu"], "--gpu"),
        (&["--list-backends", "--gpu=luid:1234"], "luid:1234"),
        (&["--list-gpus", "--gpu=1"], "--gpu"),
        (&["--render", "vulkan", "--gpu=1", "--gpu=auto"], "重复"),
        (&["--smoke-test", "software", "--gpu=0"], "CPU"),
        (&["--version", "extra"], "extra"),
    ] {
        let mut localized = vec!["--lang=zh"];
        localized.extend_from_slice(args);
        let output = run(&localized);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let error = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            output.stdout.is_empty() && error.contains(offending) && error.contains("--help"),
            "{args:?}: {error}"
        );
    }
}

#[test]
fn software_draws_and_resizes_without_a_graphics_device() {
    let output = run(&["--smoke-test", "software", "--lang", "zh-TW"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(text.starts_with("正在測試 software（軟體算繪"), "{text}");
    assert!(
        text.lines()
            .last()
            .unwrap()
            .starts_with("PASS software：繪製"),
        "{text}"
    );
    assert!(output.stderr.is_empty());
    assert!(!text.contains("GPU:"));
}

#[test]
fn missing_gpu_cannot_fall_back_to_another_device() {
    let output = run(&["--smoke-test", "d3d11", "--gpu=999999", "--lang=en"]);
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("FAIL d3d11") && error.contains("--list-gpus"),
        "{error}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PASS"));
    let strict = run(&[
        "--smoke-test",
        "gl",
        "--profile=core-3.3",
        "--gpu=999999",
        "--lang=en",
    ]);
    assert_eq!(strict.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&strict.stderr).contains("FAIL opengl [core-3.3]"));
    assert!(!String::from_utf8_lossy(&strict.stdout).contains("PASS"));
}

#[test]
fn global_language_controls_help_errors_and_smoke_results() {
    let english = run(&["--help", "--lang", "en"]);
    let help = std::str::from_utf8(&english.stdout).unwrap();
    assert!(english.status.success() && help.contains("Usage:") && help.contains("--lang"));
    assert_eq!(
        run(&["--lang=EN-us", "--render", "--help"]).stdout,
        english.stdout
    );
    let zh_help = run(&["--help", "--lang=zh-CN"]).stdout;
    let tw = run(&["--lang", "zh-TW", "--help"]);
    let tw_help = std::str::from_utf8(&tw.stdout).unwrap();
    assert!(tw.status.success() && tw.stderr.is_empty());
    assert!(tw_help.contains("Windows 圖形後端測試工具") && tw_help.contains("範例："));
    for text in [help, tw_help] {
        assert!(
            text.contains("--profile")
                && text.contains("core-4.6")
                && text.contains("dynamic-rendering")
        );
    }
    assert_ne!(tw.stdout, zh_help);
    assert_eq!(run(&["-h", "--lang=zh-Hant-HK"]).stdout, tw.stdout);
    assert_eq!(run(&["-h", "--lang=zh-SG"]).stdout, zh_help);
    let default_help = run(&["--help"]).stdout;
    assert_eq!(run(&["--lang=auto", "-h"]).stdout, default_help);
    assert_eq!(run(&["-v", "--lang=en"]).stdout, run(&["-v"]).stdout);
    for (args, expected) in [
        (
            &["--render", "software", "--width=8", "--lang", "en"][..],
            "Invalid value 8",
        ),
        (&["--oops", "--lang=en"], "Unknown command"),
        (&["--oops", "--lang=zh-MO"], "參數錯誤：未知的命令：--oops"),
        (&["--lang=en", "--lang=zh"], "more than once"),
        (&["--help", "--lang"], "--lang"),
        (&["--lang=not@locale", "--help"], "not@locale"),
    ] {
        let out = run(args);
        let error = std::str::from_utf8(&out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty() && error.contains(expected), "{error}");
    }
    let out = run(&[
        "--smoke-test",
        "software",
        "--profile=basic",
        "--lang",
        "en-US",
    ]);
    let result = std::str::from_utf8(&out.stdout).unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{result}");
    assert!(result.starts_with("Testing software (Software"), "{result}");
    assert!(
        result
            .lines()
            .last()
            .unwrap()
            .starts_with("PASS software: drawing"),
        "{result}"
    );
}

#[test]
#[ignore = "需要实际运行本机安装的显卡驱动"]
fn exercise_every_detected_backend() {
    let grouped = run(&["--list-backends", "--lang=en"]);
    assert!(
        grouped.status.success(),
        "{}",
        String::from_utf8_lossy(&grouped.stderr)
    );
    let report = String::from_utf8(grouped.stdout).unwrap();
    let mut rows = report.lines().filter(|line| !line.is_empty());

    let list = run(&["--list-backends", "--gpu=auto"]);
    assert!(list.status.success());
    let names = String::from_utf8(list.stdout).unwrap();
    assert!(
        names.lines().any(|name| name == "software"),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    for api in names.lines() {
        let result = run(&["--smoke-test", api]);
        assert!(
            result.status.success(),
            "{api}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        println!("{api}：已绘制场景、调整窗口尺寸并切换垂直同步");
    }
    let list = run(&["--list-gpus"]);
    assert!(list.status.success() && list.stderr.is_empty());
    let cards = String::from_utf8(list.stdout).unwrap();
    let mut ids = std::collections::HashSet::new();
    for (i, line) in cards.lines().enumerate() {
        let fields: Vec<_> = line.splitn(3, '\t').collect();
        let [index, id, model] = fields[..] else {
            panic!("无效的显卡记录：{line}")
        };
        assert_eq!(index, i.to_string());
        assert!(!model.is_empty() && id.starts_with("luid:") && id.len() == 21 && ids.insert(id));
        let by_id = run(&["--list-backends", "--gpu", id]);
        let by_index = run(&["--gpu", index, "--list-backends"]);
        assert_eq!(by_id.stdout, by_index.stdout);
        assert_eq!(by_id.status, by_index.status);
        let backends = String::from_utf8(by_id.stdout).unwrap();
        assert_eq!(by_id.status.success(), !backends.is_empty());
        // 分组必须与按 LUID 独立探测的结果一致，包括没有任何后端的显卡
        let title = format!("GPU {index}: {model} [{id}]");
        assert_eq!(rows.next(), Some(title.as_str()), "{report}");
        let expected = if backends.is_empty() {
            "No available backends".to_owned()
        } else {
            backends.lines().collect::<Vec<_>>().join(", ")
        };
        assert_eq!(
            rows.next(),
            Some(format!("  {expected}").as_str()),
            "{report}"
        );
        for api in backends.lines() {
            assert_ne!(api, "software");
            let out = run(&["--smoke-test", api, "--gpu", id]);
            assert!(
                out.status.success(),
                "{model} / {api}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(
                text.lines()
                    .any(|s| s.starts_with("GPU: ") && s.ends_with(&format!("[{id}]"))),
                "{text}"
            );
            assert!(text.contains(&format!("PASS {api}")), "{text}");
            println!("{model} [{id}] / {api} 通过");
        }
    }
    assert_eq!(rows.collect::<Vec<_>>(), ["CPU", "  software"], "{report}");
}
