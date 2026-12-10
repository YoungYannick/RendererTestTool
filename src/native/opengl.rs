use super::{Adapter, CLEAR, Mesh, Result, Surface, Vertex, system_dll};
macro_rules! gl_proc {
    ($gl:expr, $name:ident, $signature:ty) => {{
        let name = CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()).unwrap();
        std::mem::transmute::<*const c_void, $signature>($gl.procedure(name)?)
    }};
}
mod modern;
mod program;
use crate::i18n::text;
use libloading::Library;
pub(super) use modern::CoreVersion;
use std::ffi::{CStr, c_char, c_void};
use std::mem::offset_of;
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{Gdi::*, OpenGL::*},
    },
    core::{BOOL, Error},
};

// 启动时只导入 GDI，未安装 OpenGL 运行库时仍可测试其他图形后端
macro_rules! entry_points {
    ($($name:ident($($arg:ty),*) $(-> $out:ty)?),+ $(,)?) => {
        #[allow(non_snake_case)]
        struct Gl { $($name: unsafe extern "system" fn($($arg),*) $(-> $out)?),+, _dll: Library }
        impl Gl {
            fn load() -> Result<Self> {
                let dll = system_dll("opengl32.dll")?;
                unsafe { Ok(Self { $($name: *dll.get(concat!(stringify!($name), "\0").as_bytes())?),+, _dll: dll }) }
            }
        }
    }
}
entry_points! {
    wglCreateContext(HDC) -> HGLRC, wglDeleteContext(HGLRC) -> BOOL,
    wglMakeCurrent(HDC,HGLRC) -> BOOL, wglGetProcAddress(*const c_char) -> *const c_void,
    glClearColor(f32,f32,f32,f32), glClear(u32), glViewport(i32,i32,i32,i32),
    glEnable(u32), glBlendFunc(u32,u32), glEnableClientState(u32), glVertexPointer(i32,u32,i32,*const c_void),
    glColorPointer(i32,u32,i32,*const c_void), glDrawArrays(u32,i32,i32), glGetError() -> u32,
    glTexCoordPointer(i32,u32,i32,*const c_void), glGetString(u32)->*const c_char,
    glGetIntegerv(u32,*mut i32),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ContextProfile {
    Core,
    Compatibility,
    Mask(i32),
    BeforeProfiles,
    Unknown,
}
impl ContextProfile {
    fn label(self) -> String {
        match self {
            Self::Core => "Core".into(),
            Self::Compatibility => "Compatibility".into(),
            Self::Mask(3) => "Core + Compatibility".into(),
            Self::Mask(mask) => text!(report.gl_mask, mask = mask),
            Self::BeforeProfiles => text!(report.no_profile).into(),
            Self::Unknown => text!(report.unknown).into(),
        }
    }
}

impl Gl {
    fn procedure(&self, name: &CStr) -> Result<*const c_void> {
        let p = unsafe { (self.wglGetProcAddress)(name.as_ptr()) };
        if matches!(p as isize, -1..=3) {
            return Err(text!(error.gl_function, name = name.to_string_lossy()).into());
        }
        Ok(p)
    }
    fn string(&self, key: u32) -> String {
        let p = unsafe { (self.glGetString)(key) };
        if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }
    fn context_info(&self) -> (String, (u32, u32), ContextProfile) {
        let raw = self.string(GL_VERSION);
        let mut parts = raw.split(['.', ' ']);
        let version = parts
            .next()
            .and_then(|v| v.parse().ok())
            .zip(parts.next().and_then(|v| v.parse().ok()))
            .unwrap_or_default();
        let profile = if version == (0, 0) {
            ContextProfile::Unknown
        } else if version < (3, 2) {
            ContextProfile::BeforeProfiles
        } else {
            let mut mask = 0;
            unsafe { (self.glGetIntegerv)(0x9126, &mut mask) };
            match mask {
                1 => ContextProfile::Core,
                2 => ContextProfile::Compatibility,
                other => ContextProfile::Mask(other),
            }
        };
        (raw, version, profile)
    }
    fn supports_luid(&self, core: bool) -> Result<bool> {
        let is_id =
            |s: &[u8]| matches!(s, b"GL_EXT_memory_object_win32" | b"GL_EXT_semaphore_win32");
        if !core {
            return Ok(self
                .string(GL_EXTENSIONS)
                .split_ascii_whitespace()
                .any(|s| is_id(s.as_bytes())));
        }
        unsafe {
            let get = gl_proc!(
                self,
                glGetStringi,
                unsafe extern "system" fn(u32, u32) -> *const c_char
            );
            let mut count = 0;
            (self.glGetIntegerv)(0x821d, &mut count);
            Ok((0..count).any(|i| {
                let p = get(GL_EXTENSIONS, i as u32);
                !p.is_null() && is_id(CStr::from_ptr(p).to_bytes())
            }))
        }
    }
}
type SwapInterval = unsafe extern "system" fn(i32) -> BOOL;

struct WindowDc(HWND, HDC);
impl Drop for WindowDc {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(Some(self.0), self.1);
        }
    }
}

pub(super) struct OpenGl {
    program: Option<program::Program>,
    core: Option<(CoreVersion, modern::VertexArray)>,
    name: String,
    gl: Gl,
    dc: WindowDc,
    context: HGLRC,
    interval: Option<SwapInterval>,
    sync: Option<bool>,
}

impl OpenGl {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool, wanted: Option<&Adapter>) -> Result<Self> {
        Self::with_profile(hwnd, w, h, sync, wanted, None)
    }
    pub fn with_profile(
        hwnd: HWND,
        w: u32,
        h: u32,
        sync: bool,
        wanted: Option<&Adapter>,
        core: Option<CoreVersion>,
    ) -> Result<Self> {
        let gl = Gl::load()?;
        unsafe {
            let dc = WindowDc(hwnd, GetDC(Some(hwnd)));
            if dc.1.is_invalid() {
                return Err(Error::from_thread().into());
            }
            let desc = PIXELFORMATDESCRIPTOR {
                nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
                nVersion: 1,
                dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
                iPixelType: PFD_TYPE_RGBA,
                cColorBits: 24,
                ..Default::default()
            };
            let format = ChoosePixelFormat(dc.1, &desc);
            if format == 0 {
                return Err(text!(error.wgl_format).into());
            }
            let mut actual = PIXELFORMATDESCRIPTOR::default();
            if DescribePixelFormat(dc.1, format, size_of_val(&actual) as u32, Some(&mut actual))
                == 0
                || !actual.dwFlags.contains(desc.dwFlags)
                || actual.iPixelType != PFD_TYPE_RGBA
            {
                return Err(text!(error.wgl_rgba).into());
            }
            SetPixelFormat(dc.1, format, &actual)?;
            if actual.dwFlags.contains(PFD_GENERIC_FORMAT) {
                return Err(text!(error.gl_software).into());
            }
            let context = (gl.wglCreateContext)(dc.1);
            if context.is_invalid() {
                return Err(Error::from_thread().into());
            }
            let mut this = Self {
                name: String::new(),
                program: None,
                core: None,
                gl,
                dc,
                context,
                interval: None,
                sync: None,
            };
            (this.gl.wglMakeCurrent)(this.dc.1, context).ok()?;
            if let Some(version) = core {
                version.activate(&this.gl, this.dc.1, &mut this.context)?;
            }
            let name = this.gl.string(GL_RENDERER);
            if name.is_empty()
                || [
                    "gdi generic",
                    "llvmpipe",
                    "softpipe",
                    "swiftshader",
                    "swrast",
                    "software rasterizer",
                    "basic render",
                    "lavapipe",
                ]
                .iter()
                .any(|s| name.to_ascii_lowercase().contains(s))
            {
                return Err(text!(error.gl_software).into());
            }
            let mut id = None;
            if this.gl.supports_luid(core.is_some())? {
                let addr = (this.gl.wglGetProcAddress)(c"glGetUnsignedBytevEXT".as_ptr());
                if !matches!(addr as isize, -1..=3) {
                    let get = std::mem::transmute::<
                        *const c_void,
                        unsafe extern "system" fn(u32, *mut u8),
                    >(addr);
                    let mut bytes = [0; 8];
                    get(0x9599, bytes.as_mut_ptr());
                    if (this.gl.glGetError)() == GL_NO_ERROR && bytes != [0; 8] {
                        id = Some(u64::from_le_bytes(bytes));
                    }
                }
            }
            if wanted.is_some_and(|a| Some(a.id) != id) {
                return Err(text!(error.gl_gpu, actual = name).into());
            }
            this.name = match id {
                Some(id) => format!("{name} [luid:{id:016x}]"),
                None => name,
            };
            this.program = Some(program::Program::new(&this.gl, core)?);
            let proc = (this.gl.wglGetProcAddress)(c"wglSwapIntervalEXT".as_ptr());
            // 某些 Windows 显卡驱动用很小的整数代替空指针，表示扩展函数不可用
            if !matches!(proc as isize, -1..=3) {
                this.interval = Some(std::mem::transmute::<*const c_void, SwapInterval>(proc));
            }
            if let Some(version) = core {
                this.core = Some((version, modern::VertexArray::new(&this.gl)?));
            } else {
                (this.gl.glEnableClientState)(GL_VERTEX_ARRAY);
                (this.gl.glEnableClientState)(GL_COLOR_ARRAY);
                (this.gl.glEnableClientState)(GL_TEXTURE_COORD_ARRAY);
            }
            (this.gl.glEnable)(GL_BLEND);
            (this.gl.glBlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            (this.gl.glClearColor)(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]);
            this.configure(w, h, sync)?;
            Ok(this)
        }
    }
    fn draw_back_buffer(&self, mesh: &Mesh) -> Result<()> {
        let vertices = mesh.vertices.as_ref();
        self.program.as_ref().unwrap().set_view(&mesh.view);
        unsafe {
            (self.gl.glClear)(GL_COLOR_BUFFER_BIT);
            if let Some((_, array)) = &self.core {
                array.upload(vertices)?;
            } else {
                let base = vertices.as_ptr().cast::<u8>();
                let stride = size_of::<Vertex>() as i32;
                (self.gl.glVertexPointer)(4, GL_FLOAT, stride, base.cast());
                (self.gl.glTexCoordPointer)(
                    4,
                    GL_FLOAT,
                    stride,
                    base.wrapping_add(offset_of!(Vertex, other)).cast(),
                );
                (self.gl.glColorPointer)(
                    4,
                    GL_FLOAT,
                    stride,
                    base.wrapping_add(offset_of!(Vertex, color)).cast(),
                );
            }
            (self.gl.glDrawArrays)(GL_TRIANGLES, 0, vertices.len().try_into()?);
            let error = (self.gl.glGetError)();
            if error != GL_NO_ERROR {
                return Err(text!(error.gl, code = error).into());
            }
        }
        Ok(())
    }
}

impl Surface for OpenGl {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        unsafe {
            (self.gl.glViewport)(0, 0, w as i32, h as i32);
            self.sync = self
                .interval
                .filter(|f| f(sync as i32).as_bool())
                .map(|_| sync);
        }
        Ok(())
    }
    fn gpu_name(&self) -> Option<&str> {
        Some(&self.name)
    }
    fn api_report(&self) -> Option<String> {
        let (version, _, profile) = self.gl.context_info();
        let driver = text!(report.gl, version = version, profile = profile.label());
        let tested = match &self.core {
            Some((v, _)) => text!(report.gl_core, version = v.label(), glsl = v.glsl()),
            None => text!(report.gl_basic).into(),
        };
        Some(format!("{driver}\n{tested}"))
    }
    fn draw(&mut self, vertices: &Mesh) -> Result<bool> {
        self.draw_back_buffer(vertices)?;
        unsafe {
            SwapBuffers(self.dc.1)?;
        }
        Ok(true)
    }
    fn vsync(&self) -> Option<bool> {
        self.sync
    }
}

impl Drop for OpenGl {
    fn drop(&mut self) {
        unsafe {
            drop(self.core.take());
            drop(self.program.take());
            let _ = (self.gl.wglMakeCurrent)(HDC::default(), HGLRC::default());
            let _ = (self.gl.wglDeleteContext)(self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };

    #[test]
    #[ignore = "需要 Windows 图形会话"]
    fn rendered_fps_contains_antialiased_text() -> Result<()> {
        let window = super::super::ProbeWindow::new()?;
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
        let gpu = match OpenGl::new(window.0, 640, 360, false, None) {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("跳过帧缓冲区回读：{e}");
                return Ok(());
            }
        };
        gpu.draw_back_buffer(&crate::scene::sample_mesh()?)?;
        let mut pixels = vec![0u8; 640 * 360 * 3];
        unsafe {
            type Read = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
            gpu.gl._dll.get::<Read>(b"glReadPixels\0")?(
                0,
                0,
                640,
                360,
                GL_RGB,
                GL_UNSIGNED_BYTE,
                pixels.as_mut_ptr().cast(),
            );
            assert_eq!((gpu.gl.glGetError)(), GL_NO_ERROR);
        }
        let mut img = image::RgbImage::from_raw(640, 360, pixels).unwrap();
        image::imageops::flip_vertical_in_place(&mut img);
        let mut shades = std::collections::BTreeSet::new();
        for y in 12..35 {
            for x in 540..628 {
                shades.insert(img.get_pixel(x, y)[0]);
            }
        }
        assert!(
            shades.len() >= 12,
            "帧率文字的边缘应有抗锯齿产生的过渡色：{shades:?}"
        );
        crate::preview::save("render.png", &img);
        unsafe {
            (gpu.gl.glViewport)(0, 0, 96, 64);
        }
        check_rotated_edge(&gpu)
    }

    #[test]
    #[ignore = "需要支持 OpenGL Core 的 Windows 图形会话"]
    fn core_profiles_transform_vertices_and_draw_pixels() -> Result<()> {
        let advertised = {
            let win = super::super::ProbeWindow::new()?;
            match OpenGl::new(win.0, 96, 64, false, None) {
                Ok(gpu) => gpu.gl.context_info().1,
                Err(e) => {
                    eprintln!("跳过 OpenGL 像素回读：{e}");
                    return Ok(());
                }
            }
        };
        for version in [CoreVersion::V33, CoreVersion::V46] {
            if advertised < version.numbers() {
                eprintln!(
                    "跳过 OpenGL {} Core 像素回读：驱动报告 {advertised:?}",
                    version.label()
                );
                continue;
            }
            let win = super::super::ProbeWindow::new()?;
            let gpu = OpenGl::with_profile(win.0, 96, 64, false, None, Some(version))?;
            check_rotated_edge(&gpu)?;
        }
        Ok(())
    }

    fn check_rotated_edge(gpu: &OpenGl) -> Result<()> {
        super::super::geometry::tests::check_quarter_turn(|mesh| unsafe {
            gpu.draw_back_buffer(mesh)?;
            let mut pixels = vec![0u8; 96 * 64];
            type Read = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
            gpu.gl._dll.get::<Read>(b"glReadPixels\0")?(
                0,
                0,
                96,
                64,
                GL_RED,
                GL_UNSIGNED_BYTE,
                pixels.as_mut_ptr().cast(),
            );
            assert_eq!((gpu.gl.glGetError)(), GL_NO_ERROR);
            Ok(pixels.chunks_exact(96).rev().flatten().copied().collect())
        })
    }
}
