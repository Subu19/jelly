//! The GL programs of the glass.

use std::ffi::CStr;

use smithay::backend::renderer::gles::{
    GlesRenderer,
    ffi::{self, Gles2, types::*},
};

use crate::{GlassError, Rung};

pub(crate) struct LensProgram {
    pub id: GLuint,
    pub projection: GLint,
    pub rect: GLint,
    pub to_tex: GLint,
    pub region: GLint,
    pub tex_size: GLint,
    pub count: GLint,
    pub shape_box: GLint,
    pub corner: GLint,
    pub unbend: GLint,
    pub tint: GLint,
    pub settings: GLint,
    pub origin: GLint,
}

/// Shaders shared by every glass element of one renderer.
///
/// ponytail: the GL objects are not deleted on drop, which has no context.
/// They are made once and live as long as the renderer.
pub struct GlassPrograms {
    lens: [LensProgram; 4],
    pub(crate) downsample: GLuint,
    pub(crate) filled: GLint,
    /// Draws need no vertex data, but Smithay's attributes must stay out.
    pub(crate) vao: GLuint,
    pub(crate) fbo: GLuint,
}

impl GlassPrograms {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Self, GlassError> {
        renderer.with_context(|gl| unsafe {
            let lens = |rung: u32| -> Result<LensProgram, GlassError> {
                let vert = include_str!("glass.vert");
                let id =
                    link(gl, vert, include_str!("glass.frag"), &format!("#define RUNG {rung}\n"))?;
                let at = |name: &CStr| gl.GetUniformLocation(id, name.as_ptr());
                Ok(LensProgram {
                    id,
                    projection: at(c"u_projection"),
                    rect: at(c"u_rect"),
                    to_tex: at(c"u_to_tex"),
                    region: at(c"u_region"),
                    tex_size: at(c"u_tex_size"),
                    count: at(c"u_count"),
                    shape_box: at(c"u_box"),
                    corner: at(c"u_corner"),
                    unbend: at(c"u_unbend"),
                    tint: at(c"u_tint"),
                    settings: at(c"u_s"),
                    origin: at(c"u_origin"),
                })
            };
            let lens = [lens(0)?, lens(1)?, lens(2)?, lens(3)?];
            let downsample =
                link(gl, include_str!("downsample.vert"), include_str!("downsample.frag"), "")?;
            let filled = gl.GetUniformLocation(downsample, c"u_filled".as_ptr());
            let (mut vao, mut fbo) = (0, 0);
            gl.GenVertexArrays(1, &mut vao);
            gl.GenFramebuffers(1, &mut fbo);
            Ok(GlassPrograms { lens, downsample, filled, vao, fbo })
        })?
    }

    pub(crate) fn lens(&self, rung: Rung) -> &LensProgram {
        &self.lens[rung as usize]
    }
}

unsafe fn link(gl: &Gles2, vert: &str, frag: &str, defines: &str) -> Result<GLuint, GlassError> {
    unsafe {
        let program = gl.CreateProgram();
        for (kind, body) in [(ffi::VERTEX_SHADER, vert), (ffi::FRAGMENT_SHADER, frag)] {
            let source = format!("#version 300 es\n{defines}{body}");
            let shader = gl.CreateShader(kind);
            gl.ShaderSource(shader, 1, &source.as_ptr().cast(), &(source.len() as GLint));
            gl.CompileShader(shader);
            let mut ok = 0;
            gl.GetShaderiv(shader, ffi::COMPILE_STATUS, &mut ok);
            if ok == 0 {
                let error = log(|max, len, text| gl.GetShaderInfoLog(shader, max, len, text));
                gl.DeleteShader(shader);
                gl.DeleteProgram(program);
                return Err(GlassError::Shader(error));
            }
            gl.AttachShader(program, shader);
            // Freed together with the program.
            gl.DeleteShader(shader);
        }
        gl.LinkProgram(program);
        let mut ok = 0;
        gl.GetProgramiv(program, ffi::LINK_STATUS, &mut ok);
        if ok == 0 {
            let error = log(|max, len, text| gl.GetProgramInfoLog(program, max, len, text));
            gl.DeleteProgram(program);
            return Err(GlassError::Shader(error));
        }
        Ok(program)
    }
}

fn log(read: impl FnOnce(GLsizei, *mut GLsizei, *mut GLchar)) -> String {
    let mut text = vec![0u8; 4096];
    let mut len = 0;
    read(text.len() as GLsizei, &mut len, text.as_mut_ptr().cast());
    text.truncate(len.max(0) as usize);
    String::from_utf8_lossy(&text).into_owned()
}
