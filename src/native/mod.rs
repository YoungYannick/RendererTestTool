mod d3d10;
mod d3d11;
mod d3d12;
mod d3d9;
mod dxgi;
mod opengl;
mod software;
mod vulkan;

use crate::Backend;
use libloading::Library;
use std::{error::Error, sync::OnceLock};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(crate) type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub(crate) type SurfaceSize = winit::dpi::PhysicalSize<u32>;
const BACKGROUND: f32 = 18.0 / 255.0;
const CLEAR: [f32; 4] = [BACKGROUND, BACKGROUND, BACKGROUND, 1.0];

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub position: [f32; 2],
    pub color: [f32; 4],
}

pub(crate) trait Surface {
    fn configure(&mut self, width: u32, height: u32, vsync: bool) -> Result<()>;
    /// False means a transient frame was skipped (e.g. swapchain recreation).
    fn draw(&mut self, vertices: &[Vertex]) -> Result<bool>;
    fn vsync(&self) -> Option<bool>;
}

fn system_dll(name: &str) -> Result<Library> {
    unsafe {
        libloading::os::windows::Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32.0)
            .map(Library::from)
            .map_err(|e| format!("{name}: {e}").into())
    }
}

pub(crate) fn create(
    api: Backend,
    hwnd: HWND,
    w: u32,
    h: u32,
    sync: bool,
) -> Result<Box<dyn Surface>> {
    Ok(match api {
        Backend::D3d12 => Box::new(d3d12::D3d12::new(hwnd, w, h, sync)?),
        Backend::D3d11 => Box::new(d3d11::D3d11::new(hwnd, w, h, sync)?),
        Backend::D3d10 => Box::new(d3d10::D3d10::new(hwnd, w, h, sync)?),
        Backend::D3d9 => Box::new(d3d9::D3d9::new(hwnd, w, h, sync)?),
        Backend::OpenGl => Box::new(opengl::OpenGl::new(hwnd, w, h, sync)?),
        Backend::Vulkan => Box::new(vulkan::Vulkan::new(hwnd, w, h, sync)?),
        Backend::Software => Box::new(software::Software::new(hwnd, w, h, sync)?),
    })
}

struct ProbeWindow(HWND);

unsafe extern "system" fn probe_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

impl ProbeWindow {
    fn new() -> Result<Self> {
        let class = w!("RendererTestTool.Probe");
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            static REGISTERED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
            REGISTERED
                .get_or_init(|| {
                    let class = WNDCLASSW {
                        style: CS_OWNDC,
                        lpfnWndProc: Some(probe_proc),
                        hInstance: instance,
                        lpszClassName: class,
                        ..Default::default()
                    };
                    if RegisterClassW(&class) == 0 {
                        Err(windows::core::Error::from_thread().to_string())
                    } else {
                        Ok(())
                    }
                })
                .clone()?;
            Ok(Self(CreateWindowExW(
                Default::default(),
                class,
                None,
                WS_POPUP,
                0,
                0,
                96,
                64,
                None,
                None,
                Some(instance),
                None,
            )?))
        }
    }
}

impl Drop for ProbeWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

pub(crate) fn detect() -> impl Iterator<Item = (Backend, Result<()>)> {
    Backend::ALL.into_iter().map(|api| (api, probe(api, None)))
}

pub(crate) fn probe(api: Backend, exercise_scene: Option<&[Vertex]>) -> Result<()> {
    let window = ProbeWindow::new()?;
    let mut gpu = create(api, window.0, 96, 64, false)?;
    let vertices = [
        Vertex {
            position: [-0.8, -0.8],
            color: [1., 0., 0., 1.],
        },
        Vertex {
            position: [0., 0.8],
            color: [0., 1., 0., 1.],
        },
        Vertex {
            position: [0.8, -0.8],
            color: [0., 0., 1., 1.],
        },
    ];
    let frame = |gpu: &mut dyn Surface, mesh: &[Vertex]| -> Result<()> {
        for _ in 0..8 {
            if gpu.draw(mesh)? {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        Err("No frame could be presented".into())
    };
    frame(&mut *gpu, &vertices)?;
    if let Some(scene) = exercise_scene {
        unsafe {
            SetWindowPos(
                window.0,
                None,
                0,
                0,
                640,
                360,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        gpu.configure(640, 360, true)?;
        frame(&mut *gpu, scene)?;
        gpu.configure(640, 360, false)?;
        for _ in 0..5 {
            frame(&mut *gpu, scene)?;
        }
    }
    Ok(())
}
