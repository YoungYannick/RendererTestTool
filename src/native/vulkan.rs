use super::{Adapter, Mesh, View};
use super::{CLEAR, Result, Surface, SurfaceSize, Vertex, system_dll};
use crate::i18n::text;
use ash::{Device, Entry, Instance, khr, vk};
use libloading::Library;
use std::{ffi::CStr, io::Cursor, ptr, rc::Rc};
use windows::Win32::{Foundation::HWND, System::LibraryLoader::GetModuleHandleW};

mod dynamic;

fn has_extension(extensions: &[vk::ExtensionProperties], name: &CStr) -> bool {
    extensions
        .iter()
        .any(|e| e.extension_name_as_c_str() == Ok(name))
}

fn instance_version(loader: u32, ceiling: u32) -> u32 {
    vk::make_api_version(
        0,
        vk::api_version_major(loader),
        vk::api_version_minor(loader),
        0,
    )
    .min(ceiling)
}

fn version_label(version: u32) -> String {
    format!(
        "{}.{}.{}",
        vk::api_version_major(version),
        vk::api_version_minor(version),
        vk::api_version_patch(version)
    )
}

struct Root {
    loader_version: u32,
    instance_version: u32,
    has_device_ids: bool,
    properties2: Option<khr::get_physical_device_properties2::Instance>,
    instance: Instance,
    surface_api: khr::surface::Instance,
    surface: vk::SurfaceKHR,
    _dll: Library,
}
impl Root {
    fn new(hwnd: HWND, ceiling: u32) -> Result<Self> {
        unsafe {
            let dll = system_dll("vulkan-1.dll")?;
            let entry = Entry::from_static_fn(ash::StaticFn {
                get_instance_proc_addr: *dll.get(b"vkGetInstanceProcAddr\0")?,
            });
            let mut extensions = vec![
                khr::surface::NAME.as_ptr(),
                khr::win32_surface::NAME.as_ptr(),
            ];
            let loader_version = entry
                .try_enumerate_instance_version()?
                .unwrap_or(vk::API_VERSION_1_0);
            let instance_version = instance_version(loader_version, ceiling);
            let core_properties = instance_version >= vk::API_VERSION_1_1;
            let available = entry.enumerate_instance_extension_properties(None)?;
            let props2 = !core_properties
                && has_extension(&available, khr::get_physical_device_properties2::NAME);
            let ext_ids =
                props2 && has_extension(&available, khr::external_memory_capabilities::NAME);
            if props2 {
                extensions.push(khr::get_physical_device_properties2::NAME.as_ptr());
            }
            if ext_ids {
                extensions.push(khr::external_memory_capabilities::NAME.as_ptr());
            }
            let app = vk::ApplicationInfo::default()
                .application_name(c"RendererTestTool")
                .api_version(instance_version);
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_extension_names(&extensions),
                None,
            )?;
            let mut root = Self {
                loader_version,
                instance_version,
                has_device_ids: core_properties || ext_ids,
                properties2: props2.then(|| {
                    khr::get_physical_device_properties2::Instance::new(&entry, &instance)
                }),
                surface_api: khr::surface::Instance::new(&entry, &instance),
                instance,
                surface: vk::SurfaceKHR::null(),
                _dll: dll,
            };
            root.surface = khr::win32_surface::Instance::new(&entry, &root.instance)
                .create_win32_surface(
                    &vk::Win32SurfaceCreateInfoKHR::default()
                        .hinstance(GetModuleHandleW(None)?.0 as isize)
                        .hwnd(hwnd.0 as isize),
                    None,
                )?;
            Ok(root)
        }
    }
    fn device_id(&self, device: vk::PhysicalDevice) -> Option<u64> {
        if !self.has_device_ids {
            return None;
        }
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
        unsafe {
            if self.instance_version >= vk::API_VERSION_1_1 {
                self.instance
                    .get_physical_device_properties2(device, &mut props);
            } else {
                self.properties2
                    .as_ref()?
                    .get_physical_device_properties2(device, &mut props);
            }
        }
        (id.device_luid_valid == vk::TRUE).then(|| u64::from_le_bytes(id.device_luid))
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        unsafe {
            self.surface_api.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}

struct Swap {
    device: Device,
    api: khr::swapchain::Device,
    chain: vk::SwapchainKHR,
    extent: vk::Extent2D,
    mode: vk::PresentModeKHR,
    pass: vk::RenderPass,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    frames: Vec<vk::Framebuffer>,
    // 提交操作完成后，呈现操作可能仍在等待信号量
    // 只有再次取得对应的交换链图像后，才能复用它的信号量
    finished: Vec<vk::Semaphore>,
}

fn present_mode(modes: &[vk::PresentModeKHR], sync: bool) -> vk::PresentModeKHR {
    if !sync {
        for mode in [vk::PresentModeKHR::IMMEDIATE, vk::PresentModeKHR::MAILBOX] {
            if modes.contains(&mode) {
                return mode;
            }
        }
    }
    vk::PresentModeKHR::FIFO
}

impl Swap {
    fn new(gpu: &Vulkan) -> Result<Option<Self>> {
        let root = &gpu.root;
        let device = &gpu.device;
        unsafe {
            let caps = root
                .surface_api
                .get_physical_device_surface_capabilities(gpu.physical, root.surface)?;
            let extent = if caps.current_extent.width == u32::MAX {
                vk::Extent2D {
                    width: gpu
                        .size
                        .width
                        .clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: gpu
                        .size
                        .height
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            } else {
                caps.current_extent
            };
            if extent.width == 0 || extent.height == 0 {
                return Ok(None);
            }
            let formats = root
                .surface_api
                .get_physical_device_surface_formats(gpu.physical, root.surface)?;
            let mut fmt = *formats
                .iter()
                .find(|f| {
                    matches!(
                        f.format,
                        vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM
                    )
                })
                .or(formats.first())
                .ok_or_else(|| text!(error.vk_formats))?;
            if fmt.format == vk::Format::UNDEFINED {
                fmt.format = vk::Format::B8G8R8A8_UNORM;
            }
            let modes = root
                .surface_api
                .get_physical_device_surface_present_modes(gpu.physical, root.surface)?;
            let mode = present_mode(&modes, gpu.sync);
            let alpha = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::INHERIT,
            ]
            .into_iter()
            .find(|a| caps.supported_composite_alpha.contains(*a))
            .ok_or_else(|| text!(error.vk_alpha))?;
            let mut count = caps.min_image_count + 1;
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let mut desc = vk::SwapchainCreateInfoKHR::default()
                .surface(root.surface)
                .min_image_count(count)
                .image_format(fmt.format)
                .image_color_space(fmt.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .pre_transform(caps.current_transform)
                .composite_alpha(alpha)
                .present_mode(mode)
                .clipped(true);
            if gpu.families[0] != gpu.families[1] {
                desc = desc
                    .image_sharing_mode(vk::SharingMode::CONCURRENT)
                    .queue_family_indices(&gpu.families);
            }
            let api = khr::swapchain::Device::new(&root.instance, device);
            let chain = api.create_swapchain(&desc, None)?;
            let mut swap = Self {
                device: device.clone(),
                api,
                chain,
                extent,
                mode,
                pass: vk::RenderPass::null(),
                layout: vk::PipelineLayout::null(),
                pipeline: vk::Pipeline::null(),
                images: vec![],
                views: vec![],
                frames: vec![],
                finished: vec![],
            };
            if gpu.dynamic.is_none() {
                swap.pass = Self::render_pass(device, fmt.format)?;
            }
            let ranges = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::VERTEX)
                .size(size_of::<View>() as u32)];
            swap.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges),
                None,
            )?;
            swap.pipeline = swap.pipeline(fmt.format)?;
            swap.images = swap.api.get_swapchain_images(chain)?;
            for &image in &swap.images {
                let view = device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(fmt.format)
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .level_count(1)
                                .layer_count(1),
                        ),
                    None,
                )?;
                swap.views.push(view);
                if gpu.dynamic.is_none() {
                    swap.frames.push(
                        device.create_framebuffer(
                            &vk::FramebufferCreateInfo::default()
                                .render_pass(swap.pass)
                                .attachments(&[view])
                                .width(extent.width)
                                .height(extent.height)
                                .layers(1),
                            None,
                        )?,
                    );
                }
                swap.finished
                    .push(device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
            }
            Ok(Some(swap))
        }
    }

    fn render_pass(device: &Device, format: vk::Format) -> Result<vk::RenderPass> {
        let attachments = [vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::PRESENT_SRC_KHR)];
        let colors = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let subpass = [vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&colors)];
        let dependency = [vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)];
        unsafe {
            Ok(device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&attachments)
                    .subpasses(&subpass)
                    .dependencies(&dependency),
                None,
            )?)
        }
    }

    fn pipeline(&self, format: vk::Format) -> Result<vk::Pipeline> {
        let device = &self.device;
        let module = |data: &[u8]| -> Result<vk::ShaderModule> {
            unsafe {
                Ok(device.create_shader_module(
                    &vk::ShaderModuleCreateInfo::default()
                        .code(&ash::util::read_spv(&mut Cursor::new(data))?),
                    None,
                )?)
            }
        };
        let vs = module(include_bytes!(concat!(env!("OUT_DIR"), "/vs_main.spv")))?;
        let result = (|| -> Result<_> {
            let ps = module(include_bytes!(concat!(env!("OUT_DIR"), "/ps_main.spv")))?;
            let stages = [
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::VERTEX)
                    .module(vs)
                    .name(c"vs_main"),
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(ps)
                    .name(c"ps_main"),
            ];
            let bindings = [vk::VertexInputBindingDescription {
                binding: 0,
                stride: size_of::<Vertex>() as u32,
                input_rate: vk::VertexInputRate::VERTEX,
            }];
            let attrs = [
                vk::VertexInputAttributeDescription {
                    location: 0,
                    binding: 0,
                    format: vk::Format::R32G32B32A32_SFLOAT,
                    offset: 0,
                },
                vk::VertexInputAttributeDescription {
                    location: 1,
                    binding: 0,
                    format: vk::Format::R32G32B32A32_SFLOAT,
                    offset: 16,
                },
                vk::VertexInputAttributeDescription {
                    location: 2,
                    binding: 0,
                    format: vk::Format::R32G32B32A32_SFLOAT,
                    offset: 32,
                },
            ];
            let input = vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(&bindings)
                .vertex_attribute_descriptions(&attrs);
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewports = [vk::Viewport {
                width: self.extent.width as f32,
                height: self.extent.height as f32,
                max_depth: 1.,
                ..Default::default()
            }];
            let scissors = [vk::Rect2D {
                offset: Default::default(),
                extent: self.extent,
            }];
            let viewport = vk::PipelineViewportStateCreateInfo::default()
                .viewports(&viewports)
                .scissors(&scissors);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .line_width(1.);
            let ms = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let color = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&color);
            let mut desc = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&input)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&ms)
                .color_blend_state(&blend)
                .layout(self.layout)
                .render_pass(self.pass);
            let formats = [format];
            let mut rendering =
                vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
            if self.pass == vk::RenderPass::null() {
                desc = desc.push_next(&mut rendering);
            }
            unsafe {
                let pipelines =
                    device.create_graphics_pipelines(vk::PipelineCache::null(), &[desc], None);
                device.destroy_shader_module(ps, None);
                match pipelines {
                    Ok(p) => Ok(p[0]),
                    Err((partial, e)) => {
                        for p in partial {
                            device.destroy_pipeline(p, None);
                        }
                        Err(e.into())
                    }
                }
            }
        })();
        unsafe {
            device.destroy_shader_module(vs, None);
        }
        result
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        unsafe {
            for s in self.finished.drain(..) {
                self.device.destroy_semaphore(s, None);
            }
            for f in self.frames.drain(..) {
                self.device.destroy_framebuffer(f, None);
            }
            for v in self.views.drain(..) {
                self.device.destroy_image_view(v, None);
            }
            self.device.destroy_pipeline(self.pipeline, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_render_pass(self.pass, None);
            self.api.destroy_swapchain(self.chain, None);
        }
    }
}

pub(super) struct Vulkan {
    name: String,
    root: Rc<Root>,
    physical: vk::PhysicalDevice,
    device_version: u32,
    dynamic: Option<dynamic::Commands>,
    device: Device,
    families: [u32; 2],
    graphics: vk::Queue,
    present: vk::Queue,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    capacity: usize,
    coherent: bool,
    swap: Option<Swap>,
    size: SurfaceSize,
    sync: bool,
    dirty: bool,
}

impl Vulkan {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        Self::from_instance(
            Root::new(hwnd, vk::API_VERSION_1_1)?,
            SurfaceSize::new(w, h),
            sync,
            wanted,
            false,
        )
    }
    pub fn with_dynamic_rendering(
        hwnd: HWND,
        w: u32,
        h: u32,
        sync: bool,
        wanted: Option<&Adapter>,
    ) -> Result<Self> {
        Self::from_instance(
            Root::new(hwnd, vk::API_VERSION_1_3)?,
            SurfaceSize::new(w, h),
            sync,
            wanted,
            true,
        )
    }
    fn from_instance(
        root: Root,
        size: SurfaceSize,
        sync: bool,
        wanted: Option<&Adapter>,
        dynamic: bool,
    ) -> Result<Self> {
        let root = Rc::new(root);
        unsafe {
            let mut devices = root.instance.enumerate_physical_devices()?;
            devices.sort_by_key(|p| {
                match root.instance.get_physical_device_properties(*p).device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                    vk::PhysicalDeviceType::CPU => 3,
                    _ => 2,
                }
            });
            let mut last = None;
            for physical in devices {
                let props = root.instance.get_physical_device_properties(physical);
                if !matches!(
                    props.device_type,
                    vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU
                ) {
                    continue;
                }
                let luid = root.device_id(physical);
                if wanted.is_some_and(|a| Some(a.id) != luid) {
                    continue;
                }
                let mut name = CStr::from_ptr(props.device_name.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                if let Some(id) = luid {
                    name.push_str(&format!(" [luid:{id:016x}]"));
                }
                match Self::on_device(
                    root.clone(),
                    physical,
                    size,
                    sync,
                    name,
                    props.api_version,
                    dynamic,
                ) {
                    Ok(gpu) => return Ok(gpu),
                    Err(e) => last = Some(e),
                }
            }
            Err(last.unwrap_or_else(|| text!(error.vk_device).into()))
        }
    }
    fn on_device(
        root: Rc<Root>,
        physical: vk::PhysicalDevice,
        size: SurfaceSize,
        sync: bool,
        name: String,
        device_version: u32,
        dynamic: bool,
    ) -> Result<Self> {
        unsafe {
            let available = root
                .instance
                .enumerate_device_extension_properties(physical)?;
            if !has_extension(&available, khr::swapchain::NAME) {
                return Err(text!(error.vk_swapchain).into());
            }
            let mut extensions = vec![khr::swapchain::NAME.as_ptr()];
            let route = if dynamic {
                Some(dynamic::Route::for_device(
                    &root,
                    physical,
                    device_version,
                    &available,
                    &mut extensions,
                )?)
            } else {
                None
            };
            let props = root
                .instance
                .get_physical_device_queue_family_properties(physical);
            let mut graphics = None;
            let mut present = None;
            for (i, p) in props.iter().enumerate() {
                let i = i as u32;
                let g = p.queue_flags.contains(vk::QueueFlags::GRAPHICS);
                let s = root.surface_api.get_physical_device_surface_support(
                    physical,
                    i,
                    root.surface,
                )?;
                if g && s {
                    graphics = Some(i);
                    present = Some(i);
                    break;
                }
                if g {
                    graphics.get_or_insert(i);
                }
                if s {
                    present.get_or_insert(i);
                }
            }
            let families = [
                graphics.ok_or_else(|| text!(error.vk_graphics))?,
                present.ok_or_else(|| text!(error.vk_present))?,
            ];
            let q = |i| {
                vk::DeviceQueueCreateInfo::default()
                    .queue_family_index(i)
                    .queue_priorities(&[1.])
            };
            let mut queues = vec![q(families[0])];
            if families[0] != families[1] {
                queues.push(q(families[1]));
            }
            let mut features =
                vk::PhysicalDeviceDynamicRenderingFeatures::default().dynamic_rendering(true);
            let mut info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&extensions);
            if route.is_some() {
                info = info.push_next(&mut features);
            }
            let device = root.instance.create_device(physical, &info, None)?;
            let mut gpu = Self {
                name,
                dynamic: route.map(|route| dynamic::Commands::load(route, &root, &device)),
                device_version,
                graphics: device.get_device_queue(families[0], 0),
                present: device.get_device_queue(families[1], 0),
                root,
                physical,
                device,
                families,
                pool: vk::CommandPool::null(),
                command: vk::CommandBuffer::null(),
                fence: vk::Fence::null(),
                acquired: vk::Semaphore::null(),
                buffer: vk::Buffer::null(),
                memory: vk::DeviceMemory::null(),
                capacity: 0,
                coherent: false,
                swap: None,
                size,
                sync,
                dirty: false,
            };
            gpu.pool = gpu.device.create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(families[0]),
                None,
            )?;
            gpu.command = gpu.device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(gpu.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            gpu.fence = gpu.device.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )?;
            gpu.acquired = gpu
                .device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
            gpu.swap = Swap::new(&gpu)?;
            Ok(gpu)
        }
    }

    fn upload(&mut self, vertices: &[Vertex]) -> Result<()> {
        let bytes = size_of_val(vertices);
        unsafe {
            if bytes > self.capacity || self.buffer == vk::Buffer::null() {
                self.device.destroy_buffer(self.buffer, None);
                self.device.free_memory(self.memory, None);
                self.buffer = vk::Buffer::null();
                self.memory = vk::DeviceMemory::null();
                self.capacity = bytes
                    .max(4096)
                    .checked_next_power_of_two()
                    .ok_or_else(|| text!(error.vk_buffer))?;
                self.buffer = self.device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(self.capacity as u64)
                        .usage(vk::BufferUsageFlags::VERTEX_BUFFER),
                    None,
                )?;
                let req = self.device.get_buffer_memory_requirements(self.buffer);
                let props = self
                    .root
                    .instance
                    .get_physical_device_memory_properties(self.physical);
                let (index, ty) = props.memory_types[..props.memory_type_count as usize]
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| {
                        (req.memory_type_bits & (1 << i)) != 0
                            && t.property_flags
                                .contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
                    })
                    .max_by_key(|(_, t)| {
                        t.property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_COHERENT)
                    })
                    .ok_or_else(|| text!(error.vk_memory))?;
                self.coherent = ty
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::HOST_COHERENT);
                self.memory = self.device.allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size)
                        .memory_type_index(index as u32),
                    None,
                )?;
                self.device
                    .bind_buffer_memory(self.buffer, self.memory, 0)?;
            }
            let data = self.device.map_memory(
                self.memory,
                0,
                vk::WHOLE_SIZE,
                vk::MemoryMapFlags::empty(),
            )?;
            ptr::copy_nonoverlapping(vertices.as_ptr(), data.cast(), vertices.len());
            let flush = if self.coherent {
                Ok(())
            } else {
                self.device
                    .flush_mapped_memory_ranges(&[vk::MappedMemoryRange::default()
                        .memory(self.memory)
                        .size(vk::WHOLE_SIZE)])
            };
            self.device.unmap_memory(self.memory);
            flush?;
        }
        Ok(())
    }
}

impl Surface for Vulkan {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        let size = SurfaceSize::new(w, h);
        self.dirty |= self.size != size || self.sync != sync;
        self.size = size;
        self.sync = sync;
        Ok(())
    }
    fn gpu_name(&self) -> Option<&str> {
        Some(&self.name)
    }
    fn api_report(&self) -> Option<String> {
        let versions = text!(
            report.vk,
            loader = version_label(self.root.loader_version),
            instance = version_label(self.root.instance_version),
            device = version_label(self.device_version)
        );
        let path = match &self.dynamic {
            Some(dynamic) => text!(report.vk_dynamic, path = dynamic.label()),
            None => text!(report.vk_basic).to_owned(),
        };
        Some(format!("{versions}\n{path}"))
    }
    fn draw(&mut self, mesh: &Mesh) -> Result<bool> {
        let vertices = mesh.vertices.as_ref();
        unsafe {
            if self.dirty || self.swap.is_none() {
                self.device.device_wait_idle()?;
                self.swap = None;
                self.swap = Swap::new(self)?;
                self.dirty = false;
                if self.swap.is_none() {
                    return Ok(false);
                }
            }
            self.device.wait_for_fences(&[self.fence], true, u64::MAX)?;
            self.upload(vertices)?;
            let swap = self.swap.as_ref().unwrap();
            let (index, suboptimal) = match swap.api.acquire_next_image(
                swap.chain,
                100_000_000,
                self.acquired,
                vk::Fence::null(),
            ) {
                Ok(v) => v,
                Err(vk::Result::TIMEOUT | vk::Result::NOT_READY) => return Ok(false),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.dirty = true;
                    return Ok(false);
                }
                Err(e) => return Err(e.into()),
            };
            self.dirty |= suboptimal;
            self.device
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            let cmd = self.command;
            self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let clear = vk::ClearValue {
                color: vk::ClearColorValue { float32: CLEAR },
            };
            let area = vk::Rect2D {
                offset: Default::default(),
                extent: swap.extent,
            };
            let image = index as usize;
            if let Some(dynamic) = &self.dynamic {
                dynamic.begin(
                    &self.device,
                    cmd,
                    swap.images[image],
                    swap.views[image],
                    area,
                    clear,
                );
            } else {
                self.device.cmd_begin_render_pass(
                    cmd,
                    &vk::RenderPassBeginInfo::default()
                        .render_pass(swap.pass)
                        .framebuffer(swap.frames[image])
                        .render_area(area)
                        .clear_values(&[clear]),
                    vk::SubpassContents::INLINE,
                );
            }
            self.device
                .cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, swap.pipeline);
            self.device
                .cmd_bind_vertex_buffers(cmd, 0, &[self.buffer], &[0]);
            self.device.cmd_push_constants(
                cmd,
                swap.layout,
                vk::ShaderStageFlags::VERTEX,
                0,
                std::slice::from_raw_parts((&raw const mesh.view).cast(), size_of::<View>()),
            );
            self.device
                .cmd_draw(cmd, vertices.len().try_into()?, 1, 0, 0);
            if let Some(dynamic) = &self.dynamic {
                dynamic.end(&self.device, cmd, swap.images[image]);
            } else {
                self.device.cmd_end_render_pass(cmd);
            }
            self.device.end_command_buffer(cmd)?;
            let finished = [swap.finished[index as usize]];
            self.device.reset_fences(&[self.fence])?;
            self.device.queue_submit(
                self.graphics,
                &[vk::SubmitInfo::default()
                    .wait_semaphores(&[self.acquired])
                    .wait_dst_stage_mask(&[vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT])
                    .command_buffers(&[cmd])
                    .signal_semaphores(&finished)],
                self.fence,
            )?;
            match swap.api.queue_present(
                self.present,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&finished)
                    .swapchains(&[swap.chain])
                    .image_indices(&[index]),
            ) {
                Ok(suboptimal) => {
                    self.dirty |= suboptimal;
                    Ok(true)
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.dirty = true;
                    Ok(false)
                }
                Err(e) => Err(e.into()),
            }
        }
    }
    fn vsync(&self) -> Option<bool> {
        self.swap
            .as_ref()
            .map(|s| s.mode == vk::PresentModeKHR::FIFO)
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.swap = None;
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_semaphore(self.acquired, None);
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_buffer(self.buffer, None);
            self.device.free_memory(self.memory, None);
            self.device.destroy_device(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vsync_respects_surface_modes() {
        use vk::PresentModeKHR as M;
        assert_eq!(present_mode(&[M::FIFO], false), M::FIFO);
        assert_eq!(present_mode(&[M::FIFO, M::MAILBOX], false), M::MAILBOX);
        assert_eq!(
            present_mode(&[M::FIFO, M::IMMEDIATE, M::MAILBOX], false),
            M::IMMEDIATE
        );
        assert_eq!(present_mode(&[M::FIFO, M::IMMEDIATE], true), M::FIFO);
    }
}
