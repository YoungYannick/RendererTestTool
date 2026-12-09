use super::{CLEAR, Result, Surface, Vertex, system_dll};
use libloading::Library;
use std::ffi::{c_char, c_void};
use std::mem::offset_of;
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{Gdi::*, OpenGL::*},
    },
    core::{BOOL, Error},
};

// Only GDI is imported at startup. Even a missing OpenGL runtime must not
// prevent the user from testing an unrelated API.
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
    gl: Gl,
    dc: WindowDc,
    context: HGLRC,
    interval: Option<SwapInterval>,
    sync: Option<bool>,
}

impl OpenGl {
    pub fn new(hwnd: HWND, w: u32, h: u32, sync: bool) -> Result<Self> {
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
                return Err("No compatible WGL pixel format".into());
            }
            let mut actual = PIXELFORMATDESCRIPTOR::default();
            if DescribePixelFormat(dc.1, format, size_of_val(&actual) as u32, Some(&mut actual))
                == 0
                || !actual.dwFlags.contains(desc.dwFlags)
                || actual.iPixelType != PFD_TYPE_RGBA
            {
                return Err("No double-buffered RGBA WGL pixel format".into());
            }
            SetPixelFormat(dc.1, format, &actual)?;
            let context = (gl.wglCreateContext)(dc.1);
            if context.is_invalid() {
                return Err(Error::from_thread().into());
            }
            let mut this = Self {
                gl,
                dc,
                context,
                interval: None,
                sync: None,
            };
            (this.gl.wglMakeCurrent)(this.dc.1, context).ok()?;
            let proc = (this.gl.wglGetProcAddress)(c"wglSwapIntervalEXT".as_ptr());
            // Some Windows ICDs report small sentinel values instead of NULL.
            if !matches!(proc as isize, -1..=3) {
                this.interval = Some(std::mem::transmute::<*const c_void, SwapInterval>(proc));
            }
            (this.gl.glEnableClientState)(GL_VERTEX_ARRAY);
            (this.gl.glEnableClientState)(GL_COLOR_ARRAY);
            (this.gl.glEnable)(GL_BLEND);
            (this.gl.glBlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            (this.gl.glClearColor)(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]);
            this.configure(w, h, sync)?;
            Ok(this)
        }
    }
    fn draw_back_buffer(&self, vertices: &[Vertex]) -> Result<()> {
        unsafe {
            (self.gl.glClear)(GL_COLOR_BUFFER_BIT);
            let base = vertices.as_ptr().cast::<u8>();
            let stride = size_of::<Vertex>() as i32;
            (self.gl.glVertexPointer)(2, GL_FLOAT, stride, base.cast());
            (self.gl.glColorPointer)(
                4,
                GL_FLOAT,
                stride,
                base.wrapping_add(offset_of!(Vertex, color)).cast(),
            );
            (self.gl.glDrawArrays)(GL_TRIANGLES, 0, vertices.len().try_into()?);
            let error = (self.gl.glGetError)();
            if error != GL_NO_ERROR {
                return Err(format!("OpenGL error 0x{error:04x}").into());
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
    fn draw(&mut self, vertices: &[Vertex]) -> Result<bool> {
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
    #[ignore = "requires a Windows graphics session"]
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
        let gpu = match OpenGl::new(window.0, 640, 360, false) {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("Skipping framebuffer readback: {e}");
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
            "FPS text must have fractional coverage: {shades:?}"
        );
        crate::preview::save("render.png", &img);
        Ok(())
    }
}
