use std::fs::{self, OpenOptions};
use std::path::PathBuf;

const WINDOW_BASE_X: i32 = 48;
const WINDOW_BASE_Y: i32 = 48;
const WINDOW_STEP: i32 = 32;

struct WindowSlot {
    seq: u64,
    pid: u32,
    x: i32,
    y: i32,
    moved: bool,
}

fn window_state_path() -> PathBuf {
    std::env::temp_dir().join("RendererTestTool_render_windows.state")
}

fn window_lock_path() -> PathBuf {
    std::env::temp_dir().join("RendererTestTool_render_windows.lock")
}

fn acquire_window_lock() -> Option<std::fs::File> {
    let path = window_lock_path();
    for _ in 0..600 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Some(file),
            Err(ref error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
    None
}

fn release_window_lock(lock: std::fs::File) {
    drop(lock);
    let _ = fs::remove_file(window_lock_path());
}

fn load_window_slots() -> Vec<WindowSlot> {
    let mut slots = Vec::new();
    if let Ok(content) = fs::read_to_string(window_state_path()) {
        for line in content.lines() {
            let parts: Vec<&str> = line.split('|').collect();
            if parts.len() != 5 {
                continue;
            }
            if let (Ok(seq), Ok(pid), Ok(x), Ok(y), Ok(moved)) = (
                parts[0].parse::<u64>(),
                parts[1].parse::<u32>(),
                parts[2].parse::<i32>(),
                parts[3].parse::<i32>(),
                parts[4].parse::<u8>(),
            ) {
                slots.push(WindowSlot {
                    seq,
                    pid,
                    x,
                    y,
                    moved: moved != 0,
                });
            }
        }
    }
    slots
}

fn save_window_slots(slots: &[WindowSlot]) {
    let mut content = String::new();
    for slot in slots {
        content.push_str(&format!(
            "{}|{}|{}|{}|{}\n",
            slot.seq,
            slot.pid,
            slot.x,
            slot.y,
            if slot.moved { 1 } else { 0 }
        ));
    }
    let _ = fs::write(window_state_path(), content);
}

pub(super) fn register_window_position() -> (i32, i32) {
    let pid = std::process::id();
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    slots.retain(|slot| slot.pid != pid);

    let occupied: Vec<(i32, i32)> = slots
        .iter()
        .filter(|slot| !slot.moved)
        .map(|slot| (slot.x, slot.y))
        .collect();

    let mut position = match slots.iter().max_by_key(|slot| slot.seq) {
        Some(last) if !last.moved => (last.x + WINDOW_STEP, last.y + WINDOW_STEP),
        _ => (WINDOW_BASE_X, WINDOW_BASE_Y),
    };
    while occupied
        .iter()
        .any(|slot| slot.0 == position.0 && slot.1 == position.1)
    {
        position = (position.0 + WINDOW_STEP, position.1 + WINDOW_STEP);
    }

    let seq = slots.iter().map(|slot| slot.seq).max().unwrap_or(0) + 1;
    slots.push(WindowSlot {
        seq,
        pid,
        x: position.0,
        y: position.1,
        moved: false,
    });
    save_window_slots(&slots);

    if let Some(lock) = lock {
        release_window_lock(lock);
    }

    position
}

pub(super) fn mark_window_moved(pid: u32) {
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    for slot in slots.iter_mut() {
        if slot.pid == pid {
            slot.moved = true;
        }
    }
    save_window_slots(&slots);
    if let Some(lock) = lock {
        release_window_lock(lock);
    }
}

pub(super) fn unregister_window(pid: u32) {
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    slots.retain(|slot| slot.pid != pid);
    save_window_slots(&slots);
    if let Some(lock) = lock {
        release_window_lock(lock);
    }
}
