use super::{Adapter, Mesh, View};
use super::{CLEAR, Result, Surface, SurfaceSize, Vertex, dxgi, system_dll};
use libloading::Library;
use std::{ffi::c_void, mem::ManuallyDrop, ptr};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*, Dxgi::*},
    },
    core::{BOOL, GUID, HRESULT, Interface, s},
};

const COUNT: u32 = 2;
type Create = unsafe extern "system" fn(
    *mut c_void,
    D3D_FEATURE_LEVEL,
    *const GUID,
    *mut Option<ID3D12Device>,
) -> HRESULT;

struct Frame {
    allocator: ID3D12CommandAllocator,
    upload: Option<ID3D12Resource>,
    capacity: u32,
    last_use: u64,
}

pub(super) struct D3d12 {
    name: String,
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    chain: IDXGISwapChain3,
    heap: ID3D12DescriptorHeap,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    commands: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    serial: u64,
    frames: Vec<Frame>,
    targets: Vec<ID3D12Resource>,
    size: SurfaceSize,
    sync: bool,
    flags: DXGI_SWAP_CHAIN_FLAG,
    _dll: Library,
}

fn pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
) -> windows::core::Result<ID3D12PipelineState> {
    let elements = [
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            ..Default::default()
        },
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: s!("COLOR"),
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            AlignedByteOffset: 16,
            ..Default::default()
        },
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: s!("TEXCOORD"),
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            AlignedByteOffset: 32,
            ..Default::default()
        },
    ];
    let bytecode = |data: &'static [u8]| D3D12_SHADER_BYTECODE {
        pShaderBytecode: data.as_ptr().cast(),
        BytecodeLength: data.len(),
    };
    let blend = D3D12_RENDER_TARGET_BLEND_DESC {
        SrcBlend: D3D12_BLEND_SRC_ALPHA,
        DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D12_BLEND_OP_ADD,
        SrcBlendAlpha: D3D12_BLEND_ONE,
        DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D12_BLEND_OP_ADD,
        LogicOp: D3D12_LOGIC_OP_NOOP,
        BlendEnable: true.into(),
        RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        ..Default::default()
    };
    let stencil = D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D12_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
        StencilPassOp: D3D12_STENCIL_OP_KEEP,
        StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
    };
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        VS: bytecode(include_bytes!(concat!(env!("OUT_DIR"), "/vs5.dxbc"))),
        PS: bytecode(include_bytes!(concat!(env!("OUT_DIR"), "/ps5.dxbc"))),
        BlendState: D3D12_BLEND_DESC {
            RenderTarget: [blend; 8],
            ..Default::default()
        },
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            FrontFace: stencil,
            BackFace: stencil,
            ..Default::default()
        },
        InputLayout: D3D12_INPUT_LAYOUT_DESC {
            pInputElementDescs: elements.as_ptr(),
            NumElements: elements.len() as u32,
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    desc.RTVFormats[0] = dxgi::FORMAT;
    unsafe {
        let result = device.CreateGraphicsPipelineState(&desc);
        ManuallyDrop::drop(&mut desc.pRootSignature);
        result
    }
}

fn transition(
    commands: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
        ..Default::default()
    };
    unsafe {
        commands.ResourceBarrier(std::slice::from_ref(&barrier));
        let mut transition = ManuallyDrop::take(&mut barrier.Anonymous.Transition);
        ManuallyDrop::drop(&mut transition.pResource);
    }
}

impl D3d12 {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        let dll = system_dll("d3d12.dll")?;
        unsafe {
            let create = dll.get::<Create>(b"D3D12CreateDevice\0")?;
            let (device, name) = dxgi::hardware_device(wanted, |adapter| {
                let mut dev = None;
                create(
                    adapter.as_raw(),
                    D3D_FEATURE_LEVEL_11_0,
                    &ID3D12Device::IID,
                    &mut dev,
                )
                .ok()?;
                let dev = dev.unwrap();
                let id = dev.GetAdapterLuid();
                Ok((dev, id))
            })?;
            let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
            let mut tearing = BOOL::default();
            if let Ok(f5) = factory.cast::<IDXGIFactory5>() {
                let _ = f5.CheckFeatureSupport(
                    DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                    (&raw mut tearing).cast(),
                    size_of::<BOOL>() as u32,
                );
            }
            let flags = if tearing.as_bool() {
                DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING
            } else {
                DXGI_SWAP_CHAIN_FLAG(0)
            };
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let chain: IDXGISwapChain3 = factory
                .CreateSwapChainForHwnd(
                    &queue,
                    hwnd,
                    &DXGI_SWAP_CHAIN_DESC1 {
                        Width: w,
                        Height: h,
                        Format: dxgi::FORMAT,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        BufferCount: COUNT,
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                        Flags: flags.0 as u32,
                        ..Default::default()
                    },
                    None,
                    None,
                )?
                .cast()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            let root = device
                .CreateRootSignature(0, include_bytes!(concat!(env!("OUT_DIR"), "/root.dxbc")))?;
            let pipeline = pipeline(&device, &root)?;
            let heap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: COUNT,
                ..Default::default()
            })?;
            let mut frames = Vec::new();
            for _ in 0..COUNT {
                frames.push(Frame {
                    allocator: device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?,
                    upload: None,
                    capacity: 0,
                    last_use: 0,
                });
            }
            let commands: ID3D12GraphicsCommandList = device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &frames[0].allocator,
                &pipeline,
            )?;
            commands.Close()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let mut this = Self {
                name,
                device,
                queue,
                chain,
                heap,
                root,
                pipeline,
                commands,
                fence,
                serial: 0,
                frames,
                targets: Vec::new(),
                size: SurfaceSize::new(w, h),
                sync,
                flags,
                _dll: dll,
            };
            this.targets()?;
            Ok(this)
        }
    }

    fn descriptor(&self, i: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        unsafe {
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr
                    + i * self
                        .device
                        .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV)
                        as usize,
            }
        }
    }
    fn targets(&mut self) -> Result<()> {
        unsafe {
            for i in 0..COUNT {
                let resource: ID3D12Resource = self.chain.GetBuffer(i)?;
                self.device
                    .CreateRenderTargetView(&resource, None, self.descriptor(i as usize));
                self.targets.push(resource);
            }
        }
        Ok(())
    }
    fn wait(&self, value: u64) -> Result<()> {
        unsafe {
            if self.fence.GetCompletedValue() < value {
                // 传入空事件句柄会同步等待，无需为每一帧创建内核句柄
                self.fence.SetEventOnCompletion(value, HANDLE::default())?;
            }
        }
        Ok(())
    }
    fn idle(&mut self) -> Result<()> {
        self.serial += 1;
        unsafe {
            self.queue.Signal(&self.fence, self.serial)?;
        }
        self.wait(self.serial)
    }
}

impl Surface for D3d12 {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        self.sync = sync;
        let size = SurfaceSize::new(w, h);
        if self.size != size {
            self.idle()?;
            self.targets.clear();
            unsafe {
                self.chain
                    .ResizeBuffers(COUNT, w, h, dxgi::FORMAT, self.flags)?;
            }
            self.targets()?;
            self.size = size;
        }
        Ok(())
    }
    fn gpu_name(&self) -> Option<&str> {
        Some(&self.name)
    }
    fn draw(&mut self, mesh: &Mesh) -> Result<bool> {
        let vertices = mesh.vertices.as_ref();
        unsafe {
            let i = self.chain.GetCurrentBackBufferIndex() as usize;
            self.wait(self.frames[i].last_use)?;
            let rtv = self.descriptor(i);
            let frame = &mut self.frames[i];
            let bytes = size_of_val(vertices);
            if frame.upload.is_none() || bytes > frame.capacity as usize {
                frame.capacity = dxgi::capacity(bytes)?;
                let mut upload = None;
                self.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_UPLOAD,
                        CreationNodeMask: 1,
                        VisibleNodeMask: 1,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: frame.capacity as u64,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut upload,
                )?;
                frame.upload = upload;
            }
            let upload = frame.upload.as_ref().unwrap();
            let mut data = ptr::null_mut();
            upload.Map(0, Some(&D3D12_RANGE::default()), Some(&mut data))?;
            ptr::copy_nonoverlapping(vertices.as_ptr(), data.cast(), vertices.len());
            upload.Unmap(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: bytes,
                }),
            );
            frame.allocator.Reset()?;
            let cmd = &self.commands;
            cmd.Reset(&frame.allocator, &self.pipeline)?;
            let SurfaceSize {
                width: w,
                height: h,
            } = self.size;
            cmd.SetGraphicsRootSignature(&self.root);
            cmd.SetGraphicsRoot32BitConstants(
                0,
                (size_of::<View>() / 4) as u32,
                (&raw const mesh.view).cast(),
                0,
            );
            cmd.RSSetViewports(&[D3D12_VIEWPORT {
                Width: w as f32,
                Height: h as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]);
            cmd.RSSetScissorRects(&[RECT {
                right: w as i32,
                bottom: h as i32,
                ..Default::default()
            }]);
            transition(
                cmd,
                &self.targets[i],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            cmd.OMSetRenderTargets(1, Some(&rtv), false, None);
            cmd.ClearRenderTargetView(rtv, &CLEAR, None);
            cmd.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            cmd.IASetVertexBuffers(
                0,
                Some(&[D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: upload.GetGPUVirtualAddress(),
                    SizeInBytes: bytes as u32,
                    StrideInBytes: size_of::<Vertex>() as u32,
                }]),
            );
            cmd.DrawInstanced(vertices.len() as u32, 1, 0, 0);
            transition(
                cmd,
                &self.targets[i],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            );
            cmd.Close()?;
            self.queue.ExecuteCommandLists(&[Some(cmd.cast()?)]);
            let flags = if !self.sync && self.flags == DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING {
                DXGI_PRESENT_ALLOW_TEARING
            } else {
                DXGI_PRESENT(0)
            };
            self.chain.Present(self.sync as u32, flags).ok()?;
            self.serial += 1;
            self.queue.Signal(&self.fence, self.serial)?;
            frame.last_use = self.serial;
        }
        Ok(true)
    }
    fn vsync(&self) -> Option<bool> {
        Some(self.sync)
    }
}

impl Drop for D3d12 {
    fn drop(&mut self) {
        let _ = self.idle();
    }
}
