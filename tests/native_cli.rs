#![cfg(windows)]

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_RendererTestTool"))
        .args(args)
        .output()
        .expect("start RendererTestTool")
}

#[test]
fn unknown_backend_is_not_silently_substituted() {
    let output = run(&["--smoke-test", "unknown"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Expected a render backend"));
}

#[test]
fn software_draws_and_resizes_without_a_graphics_device() {
    let output = run(&["--smoke-test", "software"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
