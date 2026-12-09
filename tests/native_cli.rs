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
        .expect("start RendererTestTool")
}

#[test]
fn interactive_cmd_waits_for_output_and_receives_the_exit_code() {
    let exe = Path::new(env!("CARGO_BIN_EXE_RendererTestTool"));
    // Feed CMD one line per command: /c and batch files can wait even for a GUI exe.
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
    let help = run(&["--help"]);
    assert!(help.status.success() && help.stderr.is_empty());
    let text = std::str::from_utf8(&help.stdout).unwrap();
    for word in [
        "--render",
        "--smoke-test",
        "--list-backends",
        "--width",
        "--height",
        "--vsync",
        "--version",
        "--v",
        "d3d12",
        "vulkan",
        "software",
        "图形",
    ] {
        assert!(text.contains(word), "missing from help: {word}");
    }
    let nested = run(&["--render", "--help"]);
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
        (&["--render", "d3d11", "--width=640", "--width=800"], "重复"),
        (&["--smoke-test", "software", "--vsync", "1"], "--vsync"),
        (&["--list-backends", "extra"], "extra"),
        (&["--version", "extra"], "extra"),
    ] {
        let output = run(args);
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
    let output = run(&["--smoke-test", "software"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(text.lines().next().unwrap().contains("software"));
    assert!(text.lines().last().unwrap().starts_with("PASS software"));
    assert!(output.stderr.is_empty());
}

#[test]
#[ignore = "also exercises the installed graphics drivers"]
fn exercise_every_detected_backend() {
    let list = run(&["--list-backends"]);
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
        println!("{api}: drew scene, resized, toggled VSync");
    }
}
