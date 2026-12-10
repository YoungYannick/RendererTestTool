use super::{Root, has_extension};
use crate::{i18n::text, native::Result};
use ash::{Device, khr, vk};
use std::ffi::{CStr, c_char};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Route {
    Core,
    Khr,
}

impl Route {
    fn select(
        instance: u32,
        device: u32,
        has: impl Fn(&CStr) -> bool,
        enabled: &mut Vec<*const c_char>,
    ) -> Result<Self> {
        let api = instance.min(device);
        if api >= vk::API_VERSION_1_3 {
            return Ok(Self::Core);
        }
        // 旧版本需要显式启用动态渲染及其尚未进入核心的依赖
        for (promoted, name) in [
            (vk::API_VERSION_1_3, khr::dynamic_rendering::NAME),
            (vk::API_VERSION_1_2, khr::depth_stencil_resolve::NAME),
            (vk::API_VERSION_1_2, khr::create_renderpass2::NAME),
            (vk::API_VERSION_1_1, khr::multiview::NAME),
            (vk::API_VERSION_1_1, khr::maintenance2::NAME),
        ] {
            if api < promoted {
                if !has(name) {
                    return Err(text!(error.vk_dynamic_ext, name = name.to_string_lossy()).into());
                }
                enabled.push(name.as_ptr());
            }
        }
        Ok(Self::Khr)
    }

    pub(super) fn for_device(
        root: &Root,
        physical: vk::PhysicalDevice,
        version: u32,
        available: &[vk::ExtensionProperties],
        enabled: &mut Vec<*const c_char>,
    ) -> Result<Self> {
        let route = Self::select(
            root.instance_version,
            version,
            |name| has_extension(available, name),
            enabled,
        )?;
        let mut dynamic = vk::PhysicalDeviceDynamicRenderingFeatures::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut dynamic);
        unsafe {
            if root.instance_version >= vk::API_VERSION_1_1 {
                root.instance
                    .get_physical_device_features2(physical, &mut features);
            } else if let Some(ext) = &root.properties2 {
                ext.get_physical_device_features2(physical, &mut features);
            } else {
                return Err(text!(
                    error.vk_dynamic_ext,
                    name = "VK_KHR_get_physical_device_properties2"
                )
                .into());
            }
        }
        if dynamic.dynamic_rendering != vk::TRUE {
            return Err(text!(error.vk_dynamic_feature).into());
        }
        Ok(route)
    }
}

pub(super) enum Commands {
    Core,
    Khr(khr::dynamic_rendering::Device),
}

impl Commands {
    pub(super) fn load(route: Route, root: &Root, device: &Device) -> Self {
        match route {
            Route::Core => Self::Core,
            Route::Khr => Self::Khr(khr::dynamic_rendering::Device::new(&root.instance, device)),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Core => "Vulkan 1.3 core",
            Self::Khr(_) => "VK_KHR_dynamic_rendering",
        }
    }

    pub(super) fn begin(
        &self,
        device: &Device,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        view: vk::ImageView,
        area: vk::Rect2D,
        clear: vk::ClearValue,
    ) {
        let stage = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
        let layout = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        let barrier = color_barrier(image)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(layout)
            .dst_access_mask(
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::COLOR_ATTACHMENT_READ,
            );
        let colors = [vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(layout)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(clear)];
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&colors);
        unsafe {
            // 起始阶段与取得交换链图像时等待的信号量一致 每帧清屏，无需保留旧像素
            device.cmd_pipeline_barrier(
                cmd,
                stage,
                stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
            match self {
                Self::Core => device.cmd_begin_rendering(cmd, &info),
                Self::Khr(ext) => ext.cmd_begin_rendering(cmd, &info),
            }
        }
    }

    pub(super) fn end(&self, device: &Device, cmd: vk::CommandBuffer, image: vk::Image) {
        let barrier = color_barrier(image)
            .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
        unsafe {
            match self {
                Self::Core => device.cmd_end_rendering(cmd),
                Self::Khr(ext) => ext.cmd_end_rendering(cmd),
            }
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }
}

fn color_barrier(image: vk::Image) -> vk::ImageMemoryBarrier<'static> {
    vk::ImageMemoryBarrier::default()
        .image(image)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{ProbeWindow, Surface, SurfaceSize, exercise_frames, vulkan::Vulkan};

    #[test]
    fn dynamic_commands_require_both_api_versions_or_the_extension_dependencies() -> Result<()> {
        let (v10, v11, v12, v13) = (
            vk::API_VERSION_1_0,
            vk::API_VERSION_1_1,
            vk::API_VERSION_1_2,
            vk::API_VERSION_1_3,
        );
        let ext = khr::dynamic_rendering::NAME;
        let mut names = Vec::new();
        assert_eq!(Route::select(v13, v13, |_| false, &mut names)?, Route::Core);
        assert!(names.is_empty());
        for (instance, device) in [(v12, v13), (v13, v12)] {
            names.clear();
            assert_eq!(
                Route::select(instance, device, |s| s == ext, &mut names)?,
                Route::Khr
            );
            assert_eq!(names.len(), 1);
            assert_eq!(unsafe { CStr::from_ptr(names[0]) }, ext);
            assert!(Route::select(instance, device, |_| false, &mut Vec::new()).is_err());
        }
        assert!(
            Route::select(
                v13,
                v11,
                |s| s != khr::create_renderpass2::NAME,
                &mut Vec::new()
            )
            .is_err()
        );
        assert!(
            Route::select(v10, v13, |s| s != khr::maintenance2::NAME, &mut Vec::new()).is_err()
        );
        Ok(())
    }

    #[test]
    #[ignore = "需要支持 VK_KHR_dynamic_rendering 的 Windows 显卡驱动"]
    fn khr_commands_draw_and_present_after_swapchain_recreation() -> Result<()> {
        for ceiling in [vk::API_VERSION_1_2, vk::API_VERSION_1_0] {
            let window = ProbeWindow::new()?;
            let root = match Root::new(window.0, ceiling) {
                Ok(root) => root,
                Err(e) => {
                    eprintln!("跳过 Vulkan 扩展测试：{e}");
                    return Ok(());
                }
            };
            // 限制应用请求的实例版本，让支持 1.3 核心的机器也能覆盖真实的 KHR 入口
            let mut supported = false;
            for gpu in unsafe { root.instance.enumerate_physical_devices()? } {
                let props = unsafe { root.instance.get_physical_device_properties(gpu) };
                if matches!(
                    props.device_type,
                    vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU
                ) {
                    let extensions =
                        unsafe { root.instance.enumerate_device_extension_properties(gpu)? };
                    if Route::for_device(
                        &root,
                        gpu,
                        props.api_version,
                        &extensions,
                        &mut Vec::new(),
                    )
                    .is_ok()
                    {
                        supported = true;
                        break;
                    }
                }
            }
            if !supported {
                eprintln!(
                    "跳过 Vulkan {} 扩展测试：没有支持该扩展及其依赖的设备",
                    super::super::version_label(root.instance_version)
                );
                continue;
            }
            let mut gpu = Vulkan::from_instance(root, SurfaceSize::new(96, 64), false, None, true)?;
            assert!(matches!(&gpu.dynamic, Some(Commands::Khr(_))));
            exercise_frames(&window, &mut gpu, Some(&crate::scene::sample_mesh()?))?;
            let swap = gpu.swap.as_ref().unwrap();
            assert!(swap.pass == vk::RenderPass::null() && swap.frames.is_empty());
            println!("{}", gpu.api_report().unwrap());
        }
        Ok(())
    }
}
