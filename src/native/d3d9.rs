use super::{Result, Surface, SurfaceSize, Vertex, system_dll};
use crate::i18n::text;
use libloading::Library;
use std::ptr;
use windows::{
    Win32::{Foundation::HWND, Graphics::Direct3D9::*},
    core::HRESULT,
};

const DEVICE_LOST: HRESULT = HRESULT(0x88760868u32 as i32);
const NOT_RESET: HRESULT = HRESULT(0x88760869u32 as i32);

#[repr(C)]
struct ScreenVertex {
    xyzw: [f32; 4],
    argb: u32,
}

pub(super) struct D3d9 {
    device: IDirect3DDevice9,
    _d3d: IDirect3D9,
    hwnd: HWND,
    size: SurfaceSize,
    sync: bool,
    needs_reset: bool,
    batch: usize,
    converted: Vec<ScreenVertex>,
    _dll: Library,
}

fn parameters(hwnd: HWND, w: u32, h: u32, sync: bool) -> D3DPRESENT_PARAMETERS {
    D3DPRESENT_PARAMETERS {
        hDeviceWindow: hwnd,
        Windowed: true.into(),
        BackBufferWidth: w,
        BackBufferHeight: h,
        BackBufferCount: 1,
        BackBufferFormat: D3DFMT_UNKNOWN,
        SwapEffect: D3DSWAPEFFECT_DISCARD,
        PresentationInterval: if sync {
            D3DPRESENT_INTERVAL_ONE
        } else {
            D3DPRESENT_INTERVAL_IMMEDIATE
        } as u32,
        ..Default::default()
    }
}

impl D3d9 {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool) -> Result<Self> {
        let dll = system_dll("d3d9.dll")?;
        unsafe {
            let create = dll.get::<unsafe extern "system" fn(u32) -> Option<IDirect3D9>>(
                b"Direct3DCreate9\0",
            )?;
            let d3d = create(D3D_SDK_VERSION).ok_or_else(|| text!(error.d3d9_create))?;
            let mut last = None;
            for index in 0..d3d.GetAdapterCount() {
                for flags in [
                    D3DCREATE_HARDWARE_VERTEXPROCESSING,
                    D3DCREATE_SOFTWARE_VERTEXPROCESSING,
                ] {
                    let mut device = None;
                    if let Err(e) = d3d.CreateDevice(
                        index,
                        D3DDEVTYPE_HAL,
                        hwnd,
                        flags as u32,
                        &mut parameters(hwnd, w, h, sync),
                        &mut device,
                    ) {
                        last = Some(e);
                        continue;
                    }
                    let device = device.unwrap();
                    let mut caps = D3DCAPS9::default();
                    device.GetDeviceCaps(&mut caps)?;
                    let this = Self {
                        device,
                        _d3d: d3d,
                        hwnd,
                        size: SurfaceSize::new(w, h),
                        sync,
                        needs_reset: false,
                        batch: caps.MaxPrimitiveCount.clamp(1, 65535) as usize * 3,
                        converted: Vec::new(),
                        _dll: dll,
                    };
                    this.state()?;
                    return Ok(this);
                }
            }
            Err(last
                .map(Into::into)
                .unwrap_or_else(|| text!(error.d3d9_device).into()))
        }
    }

    fn state(&self) -> windows::core::Result<()> {
        unsafe {
            self.device.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)?;
            self.device
                .SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
            self.device.SetRenderState(D3DRS_LIGHTING, 0)?;
            self.device.SetRenderState(D3DRS_ZENABLE, 0)?;
            self.device.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
            self.device
                .SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
            self.device
                .SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)?;
            self.device
                .SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32)?;
            self.device
                .SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_DIFFUSE)?;
            self.device
                .SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)?;
            self.device
                .SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE)
        }
    }

    fn frame(&mut self, vertices: &[Vertex]) -> windows::core::Result<()> {
        unsafe {
            if self.needs_reset {
                match self.device.TestCooperativeLevel() {
                    Err(e) if e.code() != NOT_RESET => return Err(e),
                    _ => (),
                }
                self.device.Reset(&mut parameters(
                    self.hwnd,
                    self.size.width,
                    self.size.height,
                    self.sync,
                ))?;
                self.state()?;
                self.needs_reset = false;
            }
            self.converted.clear();
            self.converted.extend(vertices.iter().map(|v| {
                let [r, g, b, a] = v.color.map(|f| (255. * f.clamp(0., 1.)).round() as u32);
                ScreenVertex {
                    xyzw: [
                        (1. + v.position[0]) * 0.5 * self.size.width as f32 - 0.5,
                        (1. - v.position[1]) * 0.5 * self.size.height as f32 - 0.5,
                        0.,
                        1.,
                    ],
                    argb: a << 24 | r << 16 | g << 8 | b,
                }
            }));
            self.device
                .Clear(0, ptr::null(), D3DCLEAR_TARGET as u32, 0xff121212, 1., 0)?;
            self.device.BeginScene()?;
            let drawing = self.converted.chunks(self.batch).try_for_each(|chunk| {
                self.device.DrawPrimitiveUP(
                    D3DPT_TRIANGLELIST,
                    (chunk.len() / 3) as u32,
                    chunk.as_ptr().cast(),
                    size_of::<ScreenVertex>() as u32,
                )
            });
            let end = self.device.EndScene();
            drawing?;
            end?;
            self.device
                .Present(ptr::null(), ptr::null(), HWND::default(), ptr::null())
        }
    }
}

impl Surface for D3d9 {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        let size = SurfaceSize::new(w, h);
        self.needs_reset |= self.size != size || self.sync != sync;
        self.size = size;
        self.sync = sync;
        Ok(())
    }
    fn draw(&mut self, vertices: &[Vertex]) -> Result<bool> {
        match self.frame(vertices) {
            Ok(()) => Ok(true),
            Err(e) if matches!(e.code(), DEVICE_LOST | NOT_RESET) => {
                self.needs_reset = true;
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }
    fn vsync(&self) -> Option<bool> {
        Some(self.sync)
    }
}
