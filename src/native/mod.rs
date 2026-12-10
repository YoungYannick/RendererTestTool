mod d3d10;
mod d3d11;
mod d3d12;
mod d3d9;
mod dxgi;
mod geometry;
mod opengl;
mod software;
mod vulkan;

use crate::{Backend, i18n::text};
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

pub(crate) use dxgi::{Adapter, adapters};
pub(crate) use geometry::{Mesh, Vertex, View};

pub(crate) trait Surface {
    fn configure(&mut self, width: u32, height: u32, vsync: bool) -> Result<()>;
    /// 返回 false 表示已跳过当前帧，例如正在重建交换链
    fn draw(&mut self, mesh: &Mesh) -> Result<bool>;
    fn gpu_name(&self) -> Option<&str> {
        None
    }
    fn vsync(&self) -> Option<bool>;
}

fn system_dll(name: &str) -> Result<Library> {
    unsafe {
        libloading::os::windows::Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32.0)
            .map(Library::from)
            .map_err(|e| text!(error.library, name = name, error = e).into())
    }
}

pub(crate) fn create(
    api: Backend,
    hwnd: HWND,
    w: u32,
    h: u32,
    sync: bool,
    wanted: Option<&Adapter>,
) -> Result<Box<dyn Surface>> {
    Ok(match api {
        Backend::D3d12 => Box::new(d3d12::D3d12::new(hwnd, w, h, sync, wanted)?),
        Backend::D3d11 => Box::new(d3d11::D3d11::new(hwnd, w, h, sync, wanted)?),
        Backend::D3d10 => Box::new(d3d10::D3d10::new(hwnd, w, h, sync, wanted)?),
        Backend::D3d9 => Box::new(d3d9::D3d9::new(hwnd, w, h, sync, wanted)?),
        Backend::OpenGl => Box::new(opengl::OpenGl::new(hwnd, w, h, sync, wanted)?),
        Backend::Vulkan => Box::new(vulkan::Vulkan::new(hwnd, w, h, sync, wanted)?),
        Backend::Software if wanted.is_some() => return Err(text!(error.software_gpu).into()),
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

pub(crate) fn detect(
    wanted: Option<&Adapter>,
) -> impl Iterator<Item = (Backend, Result<Option<String>>)> {
    Backend::ALL
        .into_iter()
        .filter(move |api| wanted.is_none() || *api != Backend::Software)
        .map(move |api| (api, probe(api, wanted, None)))
}

pub(crate) fn probe(
    api: Backend,
    wanted: Option<&Adapter>,
    exercise_scene: Option<&Mesh>,
) -> Result<Option<String>> {
    let window = ProbeWindow::new()?;
    if api == Backend::OpenGl
        && let Some((x, y)) = wanted.and_then(|a| a.output)
    {
        unsafe {
            SetWindowPos(
                window.0,
                None,
                x,
                y,
                0,
                0,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
            )?;
        }
    }
    let mut gpu = create(api, window.0, 96, 64, false, wanted)?;
    let vertices = Mesh {
        view: View::new([0., 0., 0., 1.], 96., 64.),
        vertices: [
            Vertex::overlay([10., 56.], [1., 0., 0., 1.]),
            Vertex::overlay([48., 8.], [0., 1., 0., 1.]),
            Vertex::overlay([86., 56.], [0., 0., 1., 1.]),
        ]
        .into(),
    };
    let frame = |gpu: &mut dyn Surface, mesh: &Mesh| -> Result<()> {
        for _ in 0..8 {
            if gpu.draw(mesh)? {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        Err(text!(error.no_frame).into())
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
    Ok(gpu.gpu_name().map(str::to_owned))
}
