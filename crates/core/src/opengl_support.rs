//! `OpenGLSupport.cpp`: compiling shaders, and the ownership of OpenGL objects.
//!
//! The context must be current on the calling thread for everything here, down
//! to the drop of [`GlObjects`].

use std::sync::Arc;

use glow::HasContext;

use crate::logging::error;

/// What one renderer created. Handles are plain numbers to be copied around;
/// the objects behind them go with this.
pub struct GlObjects {
    pub gl: Arc<glow::Context>,
    programs: Vec<glow::Program>,
    buffers: Vec<glow::Buffer>,
    vertex_arrays: Vec<glow::VertexArray>,
    textures: Vec<glow::Texture>,
    framebuffers: Vec<glow::Framebuffer>,
    samplers: Vec<glow::Sampler>,
}

impl GlObjects {
    pub const fn new(gl: Arc<glow::Context>) -> Self {
        Self {
            gl,
            programs: Vec::new(),
            buffers: Vec::new(),
            vertex_arrays: Vec::new(),
            textures: Vec::new(),
            framebuffers: Vec::new(),
            samplers: Vec::new(),
        }
    }

    /// A texture with nearest sampling, left bound to `target`.
    pub fn texture(&mut self, target: u32, wrap: u32) -> Result<glow::Texture, String> {
        let gl = &self.gl;
        unsafe {
            let texture = gl.create_texture()?;
            self.textures.push(texture);
            gl.bind_texture(target, Some(texture));
            for (name, value) in [
                (glow::TEXTURE_WRAP_S, wrap),
                (glow::TEXTURE_WRAP_T, wrap),
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            ] {
                gl.tex_parameter_i32(target, name, value.cast_signed());
            }
            Ok(texture)
        }
    }

    /// A texture with no parameters set, for targets such as
    /// `TEXTURE_BUFFER` that take none.
    pub fn bare_texture(&mut self) -> Result<glow::Texture, String> {
        let texture = unsafe { self.gl.create_texture()? };
        self.textures.push(texture);
        Ok(texture)
    }

    /// A sampler with nearest filtering and the given wrap modes.
    pub fn sampler(&mut self, wrap_s: u32, wrap_t: u32) -> Result<glow::Sampler, String> {
        let gl = &self.gl;
        unsafe {
            let sampler = gl.create_sampler()?;
            self.samplers.push(sampler);
            for (name, value) in [
                (glow::TEXTURE_WRAP_S, wrap_s),
                (glow::TEXTURE_WRAP_T, wrap_t),
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            ] {
                gl.sampler_parameter_i32(sampler, name, value.cast_signed());
            }
            Ok(sampler)
        }
    }

    pub fn framebuffer(&mut self) -> Result<glow::Framebuffer, String> {
        let framebuffer = unsafe { self.gl.create_framebuffer()? };
        self.framebuffers.push(framebuffer);
        Ok(framebuffer)
    }

    pub fn framebuffers<const N: usize>(&mut self) -> Result<[glow::Framebuffer; N], String> {
        let buffers: Vec<_> = (0..N).map(|_| self.framebuffer()).collect::<Result<_, _>>()?;
        buffers.try_into().map_err(|_| String::new())
    }

    /// Left bound to `target`.
    pub fn buffer(&mut self, target: u32) -> Result<glow::Buffer, String> {
        let buffer = unsafe { self.gl.create_buffer()? };
        self.buffers.push(buffer);
        unsafe { self.gl.bind_buffer(target, Some(buffer)) };
        Ok(buffer)
    }

    /// A uniform buffer with room for a `T`.
    pub fn uniform_buffer<T: Pod>(&mut self) -> Result<glow::Buffer, String> {
        const { assert!(size_of::<T>().is_multiple_of(16)) };
        let buffer = self.buffer(glow::UNIFORM_BUFFER)?;
        let size = size_of::<T>() as i32;
        unsafe { self.gl.buffer_data_size(glow::UNIFORM_BUFFER, size, glow::STREAM_DRAW) };
        Ok(buffer)
    }

    /// Left bound, reading the vertices from the bound array buffer.
    pub fn vertex_array(&mut self) -> Result<glow::VertexArray, String> {
        let vertex_array = unsafe { self.gl.create_vertex_array()? };
        self.vertex_arrays.push(vertex_array);
        unsafe { self.gl.bind_vertex_array(Some(vertex_array)) };
        Ok(vertex_array)
    }

    /// `CompileVertexFragmentProgram`; `inputs` and `outputs` take the locations
    /// from 0 on. The program is left in use.
    pub fn program(
        &mut self,
        name: &str,
        sources: [&str; 2],
        inputs: &[&str],
        outputs: &[&str],
    ) -> Result<glow::Program, String> {
        let gl = &self.gl;
        unsafe {
            let program = gl.create_program()?;
            self.programs.push(program);

            for (kind, source) in [glow::VERTEX_SHADER, glow::FRAGMENT_SHADER].into_iter().zip(sources)
            {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                let compiled = gl.get_shader_compile_status(shader);
                let log = if compiled { String::new() } else { gl.get_shader_info_log(shader) };
                gl.attach_shader(program, shader);
                gl.delete_shader(shader); // when the program is
                if !compiled {
                    error!("OpenGL: failed to compile shader {name}: {log}");
                    return Err(format!("{name}: {log}"));
                }
            }
            for (location, input) in (0_u32..).zip(inputs) {
                gl.bind_attrib_location(program, location, input);
            }
            for (location, output) in (0_u32..).zip(outputs) {
                gl.bind_frag_data_location(program, location, output);
            }

            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                error!("OpenGL: failed to link shader program {name}: {log}");
                return Err(format!("{name}: {log}"));
            }
            gl.use_program(Some(program));
            Ok(program)
        }
    }

    /// Makes the samplers of the program in use read the texture units from 0 on.
    pub fn set_samplers(&self, program: glow::Program, names: &[&str]) {
        for (unit, name) in (0_i32..).zip(names) {
            unsafe {
                let location = self.gl.get_uniform_location(program, name);
                self.gl.uniform_1_i32(location.as_ref(), unit);
            }
        }
    }

    pub fn bind_block(&self, program: glow::Program, name: &str, binding: u32) {
        unsafe {
            if let Some(index) = self.gl.get_uniform_block_index(program, name) {
                self.gl.uniform_block_binding(program, index, binding);
            }
        }
    }
}

/// `CompileComputeProgram`. The caller owns the program.
pub fn compute_program(gl: &glow::Context, name: &str, source: &str) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        let shader = match gl.create_shader(glow::COMPUTE_SHADER) {
            Ok(shader) => shader,
            Err(e) => {
                gl.delete_program(program);
                return Err(e);
            }
        };
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        let compiled = gl.get_shader_compile_status(shader);
        let log = if compiled { String::new() } else { gl.get_shader_info_log(shader) };
        gl.attach_shader(program, shader);
        gl.delete_shader(shader); // when the program is
        if !compiled {
            error!("OpenGL: failed to compile shader {name}: {log}");
            gl.delete_program(program);
            return Err(format!("{name}: {log}"));
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            error!("OpenGL: failed to link shader program {name}: {log}");
            gl.delete_program(program);
            return Err(format!("{name}: {log}"));
        }
        Ok(program)
    }
}

impl Drop for GlObjects {
    fn drop(&mut self) {
        let gl = &self.gl;
        unsafe {
            self.programs.iter().for_each(|program| gl.delete_program(*program));
            self.buffers.iter().for_each(|buffer| gl.delete_buffer(*buffer));
            self.vertex_arrays.iter().for_each(|array| gl.delete_vertex_array(*array));
            self.textures.iter().for_each(|texture| gl.delete_texture(*texture));
            self.framebuffers.iter().for_each(|buffer| gl.delete_framebuffer(*buffer));
            self.samplers.iter().for_each(|sampler| gl.delete_sampler(*sampler));
        }
    }
}

/// What can be handed to OpenGL as bytes.
///
/// # Safety
///
/// The type has no padding and any bytes are a valid value of it.
pub unsafe trait Pod: Copy + 'static {}
unsafe impl Pod for u8 {}
unsafe impl Pod for u16 {}
unsafe impl Pod for i32 {}
unsafe impl Pod for u32 {}
unsafe impl Pod for f32 {}
unsafe impl<T: Pod, const N: usize> Pod for [T; N] {}

pub const fn bytes_of<T: Pod>(values: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), size_of_val(values)) }
}

/// Writes the elements of an array in a uniform buffer from index `first` on.
pub fn update_uniforms<T: Pod>(
    gl: &glow::Context,
    buffer: glow::Buffer,
    first: usize,
    values: &[T],
) {
    unsafe {
        gl.bind_buffer(glow::UNIFORM_BUFFER, Some(buffer));
        let offset = first.wrapping_mul(size_of::<T>()) as i32;
        gl.buffer_sub_data_u8_slice(glow::UNIFORM_BUFFER, offset, bytes_of(values));
    }
}

/// `glColorMaski`, the mask being R = 1, G = 2, B = 4, A = 8.
pub fn color_mask(gl: &glow::Context, buffer: u32, mask: u32) {
    unsafe {
        let [r, g, b, a] = [1, 2, 4, 8].map(|bit| mask & bit != 0);
        gl.color_mask_draw_buffer(buffer, r, g, b, a);
    }
}

/// For passes that just write pixels.
pub fn disable_tests_and_blending(gl: &glow::Context) {
    unsafe {
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::STENCIL_TEST);
        gl.disable(glow::BLEND);
    }
}

pub fn bind_texture(gl: &glow::Context, unit: u32, target: u32, texture: Option<glow::Texture>) {
    unsafe {
        gl.active_texture(glow::TEXTURE0.wrapping_add(unit));
        gl.bind_texture(target, texture);
    }
}

/// Draws to `framebuffer` from now on, and reads from none.
pub fn draw_to(gl: &glow::Context, framebuffer: glow::Framebuffer, [width, height]: [i32; 2]) {
    unsafe {
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
        gl.viewport(0, 0, width, height);
    }
}

/// Makes a texture what a framebuffer draws to, which is left bound.
pub fn attach_texture(gl: &glow::Context, framebuffer: glow::Framebuffer, texture: glow::Texture) {
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        let attachment = glow::COLOR_ATTACHMENT0;
        gl.framebuffer_texture(glow::FRAMEBUFFER, attachment, Some(texture), 0);
        gl.draw_buffer(attachment);
    }
}

/// The same with layers of an array texture.
pub fn attach_layers(
    gl: &glow::Context,
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
    layers: std::ops::Range<u32>,
) {
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        let mut attachments = Vec::new();
        for (attachment, layer) in (glow::COLOR_ATTACHMENT0..).zip(layers) {
            let layer = layer.cast_signed();
            gl.framebuffer_texture_layer(glow::FRAMEBUFFER, attachment, Some(texture), 0, layer);
            attachments.push(attachment);
        }
        gl.draw_buffers(&attachments);
    }
}

/// (Re)allocates a texture.
pub fn alloc_2d(
    gl: &glow::Context,
    texture: glow::Texture,
    [internal_format, format, ty]: [u32; 3],
    [width, height]: [i32; 2],
) {
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        let pixels = glow::PixelUnpackData::Slice(None);
        let internal = internal_format.cast_signed();
        gl.tex_image_2d(glow::TEXTURE_2D, 0, internal, width, height, 0, format, ty, pixels);
    }
}

pub fn alloc_array(
    gl: &glow::Context,
    texture: glow::Texture,
    [internal_format, format, ty]: [u32; 3],
    [width, height, layers]: [i32; 3],
) {
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(texture));
        gl.tex_image_3d(
            glow::TEXTURE_2D_ARRAY,
            0,
            internal_format.cast_signed(),
            width,
            height,
            layers,
            0,
            format,
            ty,
            glow::PixelUnpackData::Slice(None),
        );
    }
}

/// Formats for the two above.
pub const RGBA: [u32; 3] = [glow::RGBA, glow::RGBA, glow::UNSIGNED_BYTE];
pub const RGBA8: [u32; 3] = [glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE];
pub const RGB5_A1: [u32; 3] = [glow::RGB5_A1, glow::RGBA, glow::UNSIGNED_SHORT_1_5_5_5_REV];
pub const R8UI: [u32; 3] = [glow::R8UI, glow::RED_INTEGER, glow::UNSIGNED_BYTE];

/// Replaces rows of a texture.
pub fn upload_rows(
    gl: &glow::Context,
    texture: glow::Texture,
    [_, format, ty]: [u32; 3],
    width: i32,
    rows: std::ops::Range<i32>,
    pixels: &[u8],
) {
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            rows.start,
            width,
            rows.end.wrapping_sub(rows.start),
            format,
            ty,
            glow::PixelUnpackData::Slice(Some(pixels)),
        );
    }
}
