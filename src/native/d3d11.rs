use super::{Adapter, Mesh, View};
use super::{CLEAR, Result, Surface, SurfaceSize, Vertex, dxgi, system_dll};
use libloading::Library;
use std::{ffi::c_void, ptr};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::*},
    },
    core::{HRESULT, Interface, s},
};

type Create = unsafe extern "system" fn(
    *mut c_void,
    D3D_DRIVER_TYPE,
    HMODULE,
    u32,
    *const D3D_FEATURE_LEVEL,
    u32,
    u32,
    *const DXGI_SWAP_CHAIN_DESC,
    *mut Option<IDXGISwapChain>,
    *mut Option<ID3D11Device>,
    *mut D3D_FEATURE_LEVEL,
    *mut Option<ID3D11DeviceContext>,
) -> HRESULT;

pub(super) struct D3d11 {
    name: String,
    constants: ID3D11Buffer,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    chain: IDXGISwapChain,
    target: Option<ID3D11RenderTargetView>,
    buffer: Option<ID3D11Buffer>,
    capacity: u32,
    size: SurfaceSize,
    sync: bool,
    _dll: Library,
}

impl D3d11 {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        let dll = system_dll("d3d11.dll")?;
        unsafe {
            let create = dll.get::<Create>(b"D3D11CreateDeviceAndSwapChain\0")?;
            let ((device, context, chain), name) = dxgi::hardware_device(wanted, |adapter| {
                let (mut dev, mut ctx, mut swap) = (None, None, None);
                let levels = [
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ];
                create(
                    adapter.as_raw(),
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    0,
                    levels.as_ptr(),
                    levels.len() as u32,
                    D3D11_SDK_VERSION,
                    &dxgi::legacy_desc(hwnd, w, h),
                    &mut swap,
                    &mut dev,
                    ptr::null_mut(),
                    &mut ctx,
                )
                .ok()?;
                let dev = dev.unwrap();
                let id = dxgi::device_luid(&dev)?;
                Ok(((dev, ctx.unwrap(), swap.unwrap()), id))
            })?;
            let (mut vs, mut ps, mut layout, mut raster) = (None, None, None, None);
            device.CreateVertexShader(dxgi::VS4, None, Some(&mut vs))?;
            device.CreatePixelShader(dxgi::PS4, None, Some(&mut ps))?;
            device.CreateInputLayout(
                &[
                    D3D11_INPUT_ELEMENT_DESC {
                        SemanticName: s!("POSITION"),
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        ..Default::default()
                    },
                    D3D11_INPUT_ELEMENT_DESC {
                        SemanticName: s!("COLOR"),
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        AlignedByteOffset: 16,
                        ..Default::default()
                    },
                    D3D11_INPUT_ELEMENT_DESC {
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
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            context.VSSetShader(vs.as_ref(), None);
            context.PSSetShader(ps.as_ref(), None);
            let mut blend = None;
            let target_blend = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(
                &D3D11_BLEND_DESC {
                    RenderTarget: [target_blend; 8],
                    ..Default::default()
                },
                Some(&mut blend),
            )?;
            context.OMSetBlendState(blend.as_ref(), None, u32::MAX);
            context.IASetInputLayout(layout.as_ref());
            context.RSSetState(raster.as_ref());
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<View>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            context.VSSetConstantBuffers(0, Some(std::slice::from_ref(&constants)));
            let mut this = Self {
                name,
                constants: constants.unwrap(),
                device,
                context,
                chain,
                target: None,
                buffer: None,
                capacity: 0,
                size: SurfaceSize::new(w, h),
                sync,
                _dll: dll,
            };
            this.target(w, h)?;
            Ok(this)
        }
    }

    fn target(&mut self, w: u32, h: u32) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut self.target))?;
            self.context
                .OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None);
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: w as f32,
                Height: h as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
        }
        Ok(())
    }
    fn draw_back_buffer(&mut self, mesh: &Mesh) -> Result<()> {
        let vertices = mesh.vertices.as_ref();
        let bytes = size_of_val(vertices);
        unsafe {
            self.context.UpdateSubresource(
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
                    &D3D11_BUFFER_DESC {
                        ByteWidth: self.capacity,
                        Usage: D3D11_USAGE_DYNAMIC,
                        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut buffer),
                )?;
                self.buffer = buffer;
                self.context.IASetVertexBuffers(
                    0,
                    1,
                    Some(&self.buffer),
                    Some(&(size_of::<Vertex>() as u32)),
                    Some(&0),
                );
            }
            let buffer = self.buffer.as_ref().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            ptr::copy_nonoverlapping(vertices.as_ptr(), mapped.pData.cast(), vertices.len());
            self.context.Unmap(buffer, 0);
            self.context
                .ClearRenderTargetView(self.target.as_ref(), &CLEAR);
            self.context.Draw(vertices.len() as u32, 0);
        }
        Ok(())
    }
}

impl Surface for D3d11 {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        self.sync = sync;
        let size = SurfaceSize::new(w, h);
        if self.size != size {
            unsafe {
                self.context.OMSetRenderTargets(None, None);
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
        self.draw_back_buffer(mesh)?;
        unsafe {
            self.chain.Present(self.sync as u32, DXGI_PRESENT(0)).ok()?;
        }
        Ok(true)
    }
    fn vsync(&self) -> Option<bool> {
        Some(self.sync)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{ProbeWindow, adapters, geometry::tests::check_quarter_turn};

    #[test]
    #[ignore = "需要实际 D3D11 显卡及图形会话"]
    fn rotated_edge_reaches_each_d3d11_render_target() -> Result<()> {
        for card in adapters()? {
            let window = ProbeWindow::new()?;
            if super::super::probe(crate::Backend::D3d11, Some(&card), None).is_err() {
                continue;
            }
            let mut gpu = D3d11::new(window.0, 96, 64, false, Some(&card))?;
            let back: ID3D11Texture2D = unsafe { gpu.chain.GetBuffer(0)? };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            let mut staging = None;
            unsafe {
                back.GetDesc(&mut desc);
                desc.Usage = D3D11_USAGE_STAGING;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                desc.BindFlags = 0;
                desc.MiscFlags = 0;
                gpu.device
                    .CreateTexture2D(&desc, None, Some(&mut staging))?;
            }
            let staging = staging.unwrap();
            check_quarter_turn(|mesh| unsafe {
                gpu.draw_back_buffer(mesh)?;
                gpu.context.CopyResource(&staging, &back);
                let mut data = D3D11_MAPPED_SUBRESOURCE::default();
                gpu.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut data))?;
                let pixels = (0..64)
                    .flat_map(|y| {
                        let row = std::slice::from_raw_parts(
                            data.pData.cast::<u8>().add(y * data.RowPitch as usize),
                            96 * 4,
                        );
                        row.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>()
                    })
                    .collect();
                gpu.context.Unmap(&staging, 0);
                Ok(pixels)
            })?;
            println!("D3D11 像素回读：{}", card.label());
        }
        Ok(())
    }
}
