use super::*;

// 着色器入口来自当前驱动；所有对象在对应 WGL 上下文销毁前释放
macro_rules! procedures {
    ($($name:ident($($arg:ty),*) $(-> $out:ty)?),+ $(,)?) => {
        #[allow(non_snake_case)]
        struct Functions { $($name:unsafe extern "system" fn($($arg),*) $(-> $out)?),+ }
        impl Functions {
            fn load(gl:&Gl)->Result<Self>{
                unsafe { Ok(Self { $($name: gl_proc!(gl,$name,unsafe extern "system" fn($($arg),*) $(-> $out)?)),+ }) }
            }
        }
    }
}
procedures! {
    glCreateShader(u32)->u32, glShaderSource(u32,i32,*const *const c_char,*const i32),
    glCompileShader(u32), glGetShaderiv(u32,u32,*mut i32), glDeleteShader(u32),
    glGetShaderInfoLog(u32,i32,*mut i32,*mut c_char),
    glCreateProgram()->u32, glAttachShader(u32,u32), glLinkProgram(u32), glGetProgramiv(u32,u32,*mut i32),
    glGetProgramInfoLog(u32,i32,*mut i32,*mut c_char), glUseProgram(u32), glDeleteProgram(u32),
    glGetUniformLocation(u32,*const c_char)->i32,glUniform4fv(i32,i32,*const f32)
}

pub(super) struct Program {
    f: Functions,
    id: u32,
    rotation: i32,
    viewport: i32,
}
impl Program {
    pub fn new(gl: &Gl, core: Option<CoreVersion>) -> Result<Self> {
        let f = Functions::load(gl)?;
        unsafe {
            let id = (f.glCreateProgram)();
            let mut p = Self {
                f,
                id,
                rotation: -1,
                viewport: -1,
            };
            let f = &p.f;
            let log = |obj, get: unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char)| {
                let mut bytes = [0u8; 2048];
                let mut n = 0;
                get(obj, bytes.len() as i32, &mut n, bytes.as_mut_ptr().cast());
                text!(
                    error.gl_shader,
                    detail = String::from_utf8_lossy(&bytes[..(n as usize).min(bytes.len())])
                )
            };
            let header = core.map_or_else(
                || "#version 120".to_owned(),
                |v| format!("#version {} core", v.glsl()),
            );
            let fragment = if core.is_some() {
                "in vec4 ink; out vec4 pixel; void main(){pixel=ink;}"
            } else {
                "varying vec4 ink; void main(){gl_FragColor=ink;}"
            };
            for (kind, body) in [
                (
                    0x8b31,
                    include_str!("../../../assets/shaders/triangles.vert"),
                ),
                (0x8b30, fragment),
            ] {
                let source = format!("{header}\n{body}");
                let shader = (f.glCreateShader)(kind);
                (f.glShaderSource)(shader, 1, &source.as_ptr().cast(), &(source.len() as i32));
                (f.glCompileShader)(shader);
                let mut ok = 0;
                (f.glGetShaderiv)(shader, 0x8b81, &mut ok);
                if ok == 0 {
                    let e = log(shader, f.glGetShaderInfoLog);
                    (f.glDeleteShader)(shader);
                    return Err(e.into());
                }
                (f.glAttachShader)(id, shader);
                (f.glDeleteShader)(shader);
            }
            (f.glLinkProgram)(id);
            let mut ok = 0;
            (f.glGetProgramiv)(id, 0x8b82, &mut ok);
            if ok == 0 {
                return Err(log(id, f.glGetProgramInfoLog).into());
            }
            (f.glUseProgram)(id);
            p.rotation = (f.glGetUniformLocation)(id, c"rotation".as_ptr());
            p.viewport = (f.glGetUniformLocation)(id, c"viewport".as_ptr());
            Ok(p)
        }
    }
    pub fn set_view(&self, v: &super::super::View) {
        unsafe {
            (self.f.glUniform4fv)(self.rotation, 1, v.rotation.as_ptr());
            (self.f.glUniform4fv)(self.viewport, 1, v.viewport.as_ptr());
        }
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        unsafe {
            (self.f.glUseProgram)(0);
            (self.f.glDeleteProgram)(self.id);
        }
    }
}
