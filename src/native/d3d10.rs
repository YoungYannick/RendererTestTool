use super::{Adapter, Mesh, View};
use super::{CLEAR, Result, Surface, SurfaceSize, Vertex, dxgi, system_dll};
use libloading::Library;
use std::{ffi::c_void, ptr};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D10::*, Dxgi::Common::*, Dxgi::*},
    },
    core::{HRESULT, Interface, s},
};

type Create = unsafe extern "system" fn(
    *mut c_void,
    D3D10_DRIVER_TYPE,
    HMODULE,
    u32,
    u32,
    *const DXGI_SWAP_CHAIN_DESC,
    *mut Option<IDXGISwapChain>,
    *mut Option<ID3D10Device>,
) -> HRESULT;

pub(super) struct D3d10 {
    name: String,
    constants: ID3D10Buffer,
    device: ID3D10Device,
    chain: IDXGISwapChain,
    target: Option<ID3D10RenderTargetView>,
    buffer: Option<ID3D10Buffer>,
    capacity: u32,
    // Direct3D 10 不会为绑定到渲染管线的对象保留引用
    _pipeline: (
        ID3D10VertexShader,
        ID3D10PixelShader,
        ID3D10InputLayout,
        ID3D10RasterizerState,
        ID3D10BlendState,
    ),
    size: SurfaceSize,
    sync: bool,
    _dll: Library,
}

impl D3d10 {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        let dll = system_dll("d3d10.dll")?;
        unsafe {
            let create = dll.get::<Create>(b"D3D10CreateDeviceAndSwapChain\0")?;
            let ((device, chain), name) = dxgi::hardware_device(wanted, |adapter| {
                let (mut dev, mut swap) = (None, None);
                create(
                    adapter.as_raw(),
                    D3D10_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    0,
                    D3D10_SDK_VERSION,
                    &dxgi::legacy_desc(hwnd, w, h),
                    &mut swap,
                    &mut dev,
                )
                .ok()?;
                let dev = dev.unwrap();
                let id = dxgi::device_luid(&dev)?;
                Ok(((dev, swap.unwrap()), id))
            })?;
            let (mut vs, mut ps, mut layout, mut raster) = (None, None, None, None);
            device.CreateVertexShader(dxgi::VS4, Some(&mut vs))?;
            device.CreatePixelShader(dxgi::PS4, Some(&mut ps))?;
            device.CreateInputLayout(
                &[
                    D3D10_INPUT_ELEMENT_DESC {
                        SemanticName: s!("POSITION"),
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        ..Default::default()
                    },
                    D3D10_INPUT_ELEMENT_DESC {
                        SemanticName: s!("COLOR"),
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        AlignedByteOffset: 16,
                        ..Default::default()
                    },
                    D3D10_INPUT_ELEMENT_DESC {
                        SemanticName: s!("TEXCOORD"),
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        AlignedByteOffset: 32,
                        ..Default::default()
                    },
                ],
                dxgi::VS4,
                Some(&mut layout),
            )?;
            device.CreateRasterizerState(
                &D3D10_RASTERIZER_DESC {
                    FillMode: D3D10_FILL_SOLID,
                    CullMode: D3D10_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            device.VSSetShader(vs.as_ref());
            device.PSSetShader(ps.as_ref());
            let mut blend = None;
            device.CreateBlendState(
                &D3D10_BLEND_DESC {
                    BlendEnable: [true.into(); 8],
                    SrcBlend: D3D10_BLEND_SRC_ALPHA,
                    DestBlend: D3D10_BLEND_INV_SRC_ALPHA,
                    BlendOp: D3D10_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D10_BLEND_ONE,
                    DestBlendAlpha: D3D10_BLEND_INV_SRC_ALPHA,
                    BlendOpAlpha: D3D10_BLEND_OP_ADD,
                    RenderTargetWriteMask: [D3D10_COLOR_WRITE_ENABLE_ALL.0 as u8; 8],
                    ..Default::default()
                },
                Some(&mut blend),
            )?;
            device.OMSetBlendState(blend.as_ref(), &[1.; 4], u32::MAX);
            device.IASetInputLayout(layout.as_ref());
            device.RSSetState(raster.as_ref());
            device.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let mut constants = None;
            device.CreateBuffer(
                &D3D10_BUFFER_DESC {
                    ByteWidth: size_of::<View>() as u32,
                    Usage: D3D10_USAGE_DEFAULT,
                    BindFlags: D3D10_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            device.VSSetConstantBuffers(0, Some(std::slice::from_ref(&constants)));
            let mut this = Self {
                name,
                constants: constants.unwrap(),
                device,
                chain,
                target: None,
                buffer: None,
                capacity: 0,
                size: SurfaceSize::new(w, h),
                sync,
                _pipeline: (
                    vs.unwrap(),
                    ps.unwrap(),
                    layout.unwrap(),
                    raster.unwrap(),
                    blend.unwrap(),
                ),
                _dll: dll,
            };
            this.target(w, h)?;
            Ok(this)
        }
    }

    fn target(&mut self, w: u32, h: u32) -> Result<()> {
        unsafe {
            let back: ID3D10Texture2D = self.chain.GetBuffer(0)?;
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut self.target))?;
            self.device
                .OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None);
            self.device.RSSetViewports(Some(&[D3D10_VIEWPORT {
                Width: w,
                Height: h,
                MaxDepth: 1.,
                ..Default::default()
            }]));
        }
        Ok(())
    }
}

impl Surface for D3d10 {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        self.sync = sync;
        let size = SurfaceSize::new(w, h);
        if self.size != size {
            unsafe {
                self.device.OMSetRenderTargets(None, None);
                self.target = None;
                self.chain
                    .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
            self.target(w, h)?;
            self.size = size;
        }
        Ok(())
    }

    fn gpu_name(&self) -> Option<&str> {
        Some(&self.name)
    }
    fn draw(&mut self, mesh: &Mesh) -> Result<bool> {
        let vertices = mesh.vertices.as_ref();
        let bytes = size_of_val(vertices);
        unsafe {
            self.device.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&raw const mesh.view).cast(),
                0,
                0,
            );
            if self.buffer.is_none() || bytes > self.capacity as usize {
                self.capacity = dxgi::capacity(bytes)?;
                let mut buffer = None;
                self.device.CreateBuffer(
                    &D3D10_BUFFER_DESC {
                        ByteWidth: self.capacity,
                        Usage: D3D10_USAGE_DYNAMIC,
                        BindFlags: D3D10_BIND_VERTEX_BUFFER.0 as u32,
                        CPUAccessFlags: D3D10_CPU_ACCESS_WRITE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut buffer),
                )?;
                self.device.IASetVertexBuffers(
                    0,
                    1,
                    Some(&buffer),
                    Some(&(size_of::<Vertex>() as u32)),
                    Some(&0),
                );
                self.buffer = buffer;
            }
            let buffer = self.buffer.as_ref().unwrap();
            let mut data = ptr::null_mut();
            buffer.Map(D3D10_MAP_WRITE_DISCARD, 0, &mut data)?;
            ptr::copy_nonoverlapping(vertices.as_ptr(), data.cast(), vertices.len());
            buffer.Unmap();
            self.device
                .ClearRenderTargetView(self.target.as_ref(), &CLEAR);
            self.device.Draw(vertices.len() as u32, 0);
            self.chain.Present(self.sync as u32, DXGI_PRESENT(0)).ok()?;
        }
        Ok(true)
    }
    fn vsync(&self) -> Option<bool> {
        Some(self.sync)
    }
}
