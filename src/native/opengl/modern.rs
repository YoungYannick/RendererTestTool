use super::*;

#[derive(Clone, Copy)]
pub(in crate::native) enum CoreVersion {
    V33,
    V46,
}
impl CoreVersion {
    pub(super) fn numbers(self) -> (u32, u32) {
        match self {
            Self::V33 => (3, 3),
            Self::V46 => (4, 6),
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::V33 => "3.3",
            Self::V46 => "4.6",
        }
    }
    pub(super) fn glsl(self) -> &'static str {
        match self {
            Self::V33 => "330",
            Self::V46 => "460",
        }
    }
    pub(super) fn activate(self, gl: &Gl, dc: HDC, current: &mut HGLRC) -> Result<()> {
        let (major, minor) = self.numbers();
        // 传统上下文只用于查找 WGL 入口 切换成功后，所有 GL 函数都从最终上下文加载
        unsafe {
            let create = gl_proc!(
                gl,
                wglCreateContextAttribsARB,
                unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC
            );
            let attrs = [0x2091, major as i32, 0x2092, minor as i32, 0x9126, 1, 0];
            let ctx = create(dc, HGLRC::default(), attrs.as_ptr());
            if ctx.is_invalid() {
                return Err(text!(
                    error.gl_core,
                    version = self.label(),
                    detail = Error::from_thread()
                )
                .into());
            }
            if let Err(e) = (gl.wglMakeCurrent)(dc, ctx).ok() {
                let _ = (gl.wglDeleteContext)(ctx);
                return Err(e.into());
            }
            (gl.wglDeleteContext)(std::mem::replace(current, ctx)).ok()?;
            let (actual, version, profile) = gl.context_info();
            if version < (major, minor) || profile != ContextProfile::Core {
                return Err(text!(
                    error.gl_profile,
                    wanted = self.label(),
                    actual = actual,
                    profile = profile.label()
                )
                .into());
            }
        }
        Ok(())
    }
}

type Generate = unsafe extern "system" fn(i32, *mut u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
const ARRAY_BUFFER: u32 = 0x8892;

pub(super) struct VertexArray {
    vao: u32,
    vbo: u32,
    delete_vao: Delete,
    delete_vbo: Delete,
    bind_vao: unsafe extern "system" fn(u32),
    bind_vbo: unsafe extern "system" fn(u32, u32),
    buffer_data: unsafe extern "system" fn(u32, isize, *const c_void, u32),
}
impl VertexArray {
    pub(super) fn new(gl: &Gl) -> Result<Self> {
        unsafe {
            let gen_vao = gl_proc!(gl, glGenVertexArrays, Generate);
            let gen_vbo = gl_proc!(gl, glGenBuffers, Generate);
            let enable = gl_proc!(
                gl,
                glEnableVertexAttribArray,
                unsafe extern "system" fn(u32)
            );
            let pointer = gl_proc!(
                gl,
                glVertexAttribPointer,
                unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void)
            );
            let mut a = Self {
                vao: 0,
                vbo: 0,
                delete_vao: gl_proc!(gl, glDeleteVertexArrays, Delete),
                delete_vbo: gl_proc!(gl, glDeleteBuffers, Delete),
                bind_vao: gl_proc!(gl, glBindVertexArray, unsafe extern "system" fn(u32)),
                bind_vbo: gl_proc!(gl, glBindBuffer, unsafe extern "system" fn(u32, u32)),
                buffer_data: gl_proc!(
                    gl,
                    glBufferData,
                    unsafe extern "system" fn(u32, isize, *const c_void, u32)
                ),
            };
            gen_vao(1, &mut a.vao);
            gen_vbo(1, &mut a.vbo);
            (a.bind_vao)(a.vao);
            (a.bind_vbo)(ARRAY_BUFFER, a.vbo);
            for (i, offset) in [
                offset_of!(Vertex, position),
                offset_of!(Vertex, color),
                offset_of!(Vertex, other),
            ]
            .into_iter()
            .enumerate()
            {
                enable(i as u32);
                pointer(
                    i as u32,
                    4,
                    GL_FLOAT,
                    0,
                    size_of::<Vertex>() as i32,
                    offset as *const c_void,
                );
            }
            let error = (gl.glGetError)();
            if error != GL_NO_ERROR {
                return Err(text!(error.gl, code = error).into());
            }
            Ok(a)
        }
    }
    pub(super) fn upload(&self, vertices: &[Vertex]) -> Result<()> {
        unsafe {
            (self.bind_vao)(self.vao);
            (self.bind_vbo)(ARRAY_BUFFER, self.vbo);
            (self.buffer_data)(
                ARRAY_BUFFER,
                size_of_val(vertices).try_into()?,
                vertices.as_ptr().cast(),
                0x88e0,
            );
        }
        Ok(())
    }
}
impl Drop for VertexArray {
    fn drop(&mut self) {
        unsafe {
            (self.delete_vao)(1, &self.vao);
            (self.delete_vbo)(1, &self.vbo);
        }
    }
}
