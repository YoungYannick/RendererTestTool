use super::{Adapter, Mesh, Result, Surface, SurfaceSize, Vertex, adapters, dxgi, system_dll};
use crate::i18n::text;
use libloading::Library;
use std::{ptr, rc::Rc};
use windows::{
    Win32::{
        Foundation::{HWND, LUID},
        Graphics::Direct3D9::*,
    },
    core::HRESULT,
};

const DEVICE_LOST: HRESULT = HRESULT(0x88760868u32 as i32);
const NOT_RESET: HRESULT = HRESULT(0x88760869u32 as i32);

pub(super) struct D3d9 {
    name: String,
    layout: IDirect3DVertexDeclaration9,
    shader: IDirect3DVertexShader9,
    pixel: IDirect3DPixelShader9,
    device: IDirect3DDevice9,
    _d3d: IDirect3D9Ex,
    hwnd: HWND,
    size: SurfaceSize,
    sync: bool,
    needs_reset: bool,
    batch: usize,
    _dll: Rc<Library>,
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
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        let dll = Rc::new(system_dll("d3d9.dll")?);
        unsafe {
            let create = dll
                .get::<unsafe extern "system" fn(u32, *mut Option<IDirect3D9Ex>) -> HRESULT>(
                    b"Direct3DCreate9Ex\0",
                )?;
            let mut d3d = None;
            create(D3D_SDK_VERSION, &mut d3d).ok()?;
            let d3d = d3d.ok_or_else(|| text!(error.d3d9_create))?;
            let hardware = adapters()?;
            let mut last = None;
            for index in 0..d3d.GetAdapterCount() {
                let mut id = LUID::default();
                if d3d.GetAdapterLUID(index, &mut id).is_err() {
                    continue;
                }
                let Some(info) = hardware
                    .iter()
                    .find(|a| a.id == dxgi::luid(id) && wanted.is_none_or(|w| w.id == a.id))
                else {
                    continue;
                };
                match Self::on_adapter(&d3d, index, info, hwnd, w, h, sync, dll.clone()) {
                    Ok(gpu) => return Ok(gpu),
                    Err(e) => last = Some(e),
                }
            }
            Err(last.unwrap_or_else(|| text!(error.d3d9_device).into()))
        }
    }

    fn on_adapter(
        d3d: &IDirect3D9Ex,
        index: u32,
        info: &Adapter,
        hwnd: HWND,
        w: u32,
        h: u32,
        sync: bool,
        dll: Rc<Library>,
    ) -> Result<Self> {
        unsafe {
            let mut device = None;
            d3d.CreateDevice(
                index,
                D3DDEVTYPE_HAL,
                hwnd,
                D3DCREATE_HARDWARE_VERTEXPROCESSING as u32,
                &mut parameters(hwnd, w, h, sync),
                &mut device,
            )?;
            let device = device.unwrap();
            let mut created = D3DDEVICE_CREATION_PARAMETERS::default();
            device.GetCreationParameters(&mut created)?;
            let mut actual = LUID::default();
            d3d.GetAdapterLUID(created.AdapterOrdinal, &mut actual)?;
            dxgi::verify(info, actual)?;
            let mut caps = D3DCAPS9::default();
            device.GetDeviceCaps(&mut caps)?;
            let elem = |offset, usage: D3DDECLUSAGE| D3DVERTEXELEMENT9 {
                Stream: 0,
                Offset: offset,
                Type: D3DDECLTYPE_FLOAT4.0 as u8,
                Method: 0,
                Usage: usage.0 as u8,
                UsageIndex: 0,
            };
            let layout = device.CreateVertexDeclaration(
                [
                    elem(0, D3DDECLUSAGE_POSITION),
                    elem(16, D3DDECLUSAGE_COLOR),
                    elem(32, D3DDECLUSAGE_TEXCOORD),
                    D3DVERTEXELEMENT9 {
                        Stream: 0xff,
                        Type: D3DDECLTYPE_UNUSED.0 as u8,
                        ..Default::default()
                    },
                ]
                .as_ptr(),
            )?;
            let words = |bytes: &[u8]| {
                bytes
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>()
            };
            let shader = device.CreateVertexShader(
                words(include_bytes!(concat!(env!("OUT_DIR"), "/vs3.dxbc"))).as_ptr(),
            )?;
            let pixel = device.CreatePixelShader(
                words(include_bytes!(concat!(env!("OUT_DIR"), "/ps3.dxbc"))).as_ptr(),
            )?;
            let this = Self {
                name: info.label(),
                layout,
                shader,
                pixel,
                device,
                _d3d: d3d.clone(),
                hwnd,
                size: SurfaceSize::new(w, h),
                sync,
                needs_reset: false,
                batch: caps.MaxPrimitiveCount.clamp(1, 65535) as usize * 3,
                _dll: dll,
            };
            this.state()?;
            Ok(this)
        }
    }

    fn state(&self) -> windows::core::Result<()> {
        unsafe {
            self.device.SetVertexDeclaration(&self.layout)?;
            self.device.SetVertexShader(&self.shader)?;
            self.device.SetPixelShader(&self.pixel)?;
            self.device
                .SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
            self.device.SetRenderState(D3DRS_LIGHTING, 0)?;
            self.device.SetRenderState(D3DRS_ZENABLE, 0)?;
            self.device.SetRenderState(D3DRS_ALPHABLENDENABLE, 1)?;
            self.device
                .SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)?;
            self.device
                .SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)
        }
    }

    fn frame(&mut self, mesh: &Mesh) -> windows::core::Result<()> {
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
            self.device
                .SetVertexShaderConstantF(0, (&raw const mesh.view).cast(), 2)?;
            self.device
                .Clear(0, ptr::null(), D3DCLEAR_TARGET as u32, 0xff121212, 1., 0)?;
            self.device.BeginScene()?;
            let drawing = mesh.vertices.chunks(self.batch).try_for_each(|chunk| {
                self.device.DrawPrimitiveUP(
                    D3DPT_TRIANGLELIST,
                    (chunk.len() / 3) as u32,
                    chunk.as_ptr().cast(),
                    size_of::<Vertex>() as u32,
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
    fn gpu_name(&self) -> Option<&str> {
        Some(&self.name)
    }
    fn draw(&mut self, mesh: &Mesh) -> Result<bool> {
        match self.frame(mesh) {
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
