use super::Result;
use windows::Win32::{
    Foundation::HWND,
    Graphics::{Dxgi::Common::*, Dxgi::*},
};

pub(super) const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
pub(super) const VS4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs4.dxbc"));
pub(super) const PS4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps4.dxbc"));

pub(super) fn hardware_device<T>(mut create: impl FnMut(&IDXGIAdapter1) -> Result<T>) -> Result<T> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut last = None;
        for i in 0.. {
            let adapter = match factory.EnumAdapters1(i) {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e.into()),
            };
            if adapter.GetDesc1()?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            match create(&adapter) {
                Ok(device) => return Ok(device),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| "No hardware DXGI adapter".into()))
    }
}

pub(super) fn legacy_desc(hwnd: HWND, width: u32, height: u32) -> DXGI_SWAP_CHAIN_DESC {
    DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: width,
            Height: height,
            Format: FORMAT,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 1,
        OutputWindow: hwnd,
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        ..Default::default()
    }
}

pub(super) fn capacity(bytes: usize) -> Result<u32> {
    bytes
        .max(4096)
        .checked_next_power_of_two()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| "Scene exceeds Direct3D vertex buffer size limit".into())
}
