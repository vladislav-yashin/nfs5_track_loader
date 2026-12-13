//! Our own draw pipeline, and the state it has to give back.
//!
//! The accelerated path interrupts the driver mid-frame, with the driver's own
//! shaders, dynamic buffers and blend state bound. It therefore owns nothing it
//! does not restore: input assembly, both shader stages and the blend state are
//! saved before our draw and put back immediately after it.
//!
//! What it deliberately does *not* touch is as important as what it does:
//!
//! - the render targets and the depth stencil view stay the driver's, so our
//!   geometry depth-tests against the driver's own depth buffer;
//! - the rasterizer state stays the driver's, so culling, the scissor rect and
//!   the depth bias behave exactly as they do for the driver's own draws. Drawing
//!   the same triangles under the same rasterizer state cannot introduce a
//!   winding or clipping difference;
//! - the viewport stays the driver's, which is what stretches the logical frame
//!   over the render target.
//!
//! The headless test at the bottom of this file is the offline proof of the M1
//! requirement: it creates a WARP device, clears a known background, draws two
//! triangles through this pipeline, and compares every pixel against a CPU
//! reference rasteriser written for that comparison. It also checks that a draw
//! hands every piece of state back.

#![cfg(windows)]

use crate::render::batch::Bucket;
use crate::render::d3d11::{self, Com};
use crate::render::page::Class;
use crate::render::shader;
use crate::render::vertex;

/// Constant buffer contents, matching `DrawConstants` in both shaders.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrawConstants {
    target: [f32; 4],
    fog_colour: [f32; 4],
    cutout: [f32; 4],
}

/// Per-draw settings that do not come from the vertex stream.
pub use crate::render::vertex::Settings;

/// One bucket to draw, with the page its texture was captured into.
#[derive(Debug, Clone, Copy)]
pub struct Draw<'a> {
    pub page: Com,
    pub bucket: &'a Bucket,
}

/// Largest vertex buffer the accelerated path allocates, in vertices.
///
/// A bucket holds several submissions now, so the buffer is far larger than the
/// engine's per-call staging span; it is bounded by the 16-bit index format.
const VERTEX_CAPACITY: u32 = crate::render::batch::DEFAULT_VERTEX_CAPACITY as u32;
/// Largest index buffer, in indices: three per vertex of the vertex buffer.
const INDEX_CAPACITY: u32 = crate::render::batch::DEFAULT_INDEX_CAPACITY as u32;
/// Alpha reference the plug-in's own alpha test emulation uses (`ALPHAREF/255`
/// with the default 128), which is what a cut-out page is drawn with.
const CUTOUT_REFERENCE: f32 = 128.0 / 255.0;

/// The interface objects one accelerated draw uses.
pub struct Pipeline {
    context: Com,
    vertex_shader: Com,
    pixel_shader: Com,
    layout: Com,
    vertex_buffer: Com,
    index_buffer: Com,
    constants: Com,
    sampler: Com,
    /// `SRC_ALPHA` over `INV_SRC_ALPHA`, for a page with fractional alpha.
    blend: Com,
    /// Blending off, for a page whose alpha is only ever 0 or 255.
    opaque: Com,
    /// Depth test with depth write, for a cut-out page.
    depth_write: Com,
    /// Depth test without depth write, for a blended page.
    depth_read: Com,
}

impl Pipeline {
    /// Creates the shaders, buffers and states on the captured device.
    ///
    /// # Safety
    ///
    /// `device` and `context` must be the captured, live device and its
    /// immediate context.
    pub unsafe fn new(device: Com, context: Com) -> Result<Self, String> {
        let vertex_bytecode = shader::vertex()?;
        let pixel_bytecode = shader::pixel()?;

        let vertex_shader = unsafe { device.create_vertex_shader(&vertex_bytecode) }
            .ok_or("the vertex shader was not created")?;
        let pixel_shader = unsafe { device.create_pixel_shader(&pixel_bytecode) }
            .ok_or("the pixel shader was not created")?;

        let elements = [
            d3d11::InputElement {
                semantic_name: shader::SEMANTIC_POSITION.as_ptr(),
                semantic_index: 0,
                format: d3d11::format::R32G32B32A32_FLOAT,
                input_slot: 0,
                aligned_byte_offset: vertex::OFFSET_X,
                input_slot_class: d3d11::INPUT_PER_VERTEX,
                instance_data_step_rate: 0,
            },
            d3d11::InputElement {
                semantic_name: shader::SEMANTIC_DIFFUSE.as_ptr(),
                semantic_index: 0,
                format: d3d11::format::B8G8R8A8_UNORM,
                input_slot: 0,
                aligned_byte_offset: vertex::OFFSET_DIFFUSE,
                input_slot_class: d3d11::INPUT_PER_VERTEX,
                instance_data_step_rate: 0,
            },
            d3d11::InputElement {
                semantic_name: shader::SEMANTIC_SPECULAR.as_ptr(),
                semantic_index: 1,
                format: d3d11::format::B8G8R8A8_UNORM,
                input_slot: 0,
                aligned_byte_offset: vertex::OFFSET_SPECULAR,
                input_slot_class: d3d11::INPUT_PER_VERTEX,
                instance_data_step_rate: 0,
            },
            d3d11::InputElement {
                semantic_name: shader::SEMANTIC_UV0.as_ptr(),
                semantic_index: 0,
                format: d3d11::format::R32G32_FLOAT,
                input_slot: 0,
                aligned_byte_offset: vertex::OFFSET_U0,
                input_slot_class: d3d11::INPUT_PER_VERTEX,
                instance_data_step_rate: 0,
            },
        ];
        let layout = unsafe { device.create_input_layout(&elements, &vertex_bytecode) }
            .ok_or("the input layout was not created")?;

        let vertex_buffer = unsafe {
            device.create_buffer(
                &d3d11::BufferDesc {
                    byte_width: VERTEX_CAPACITY * vertex::STRIDE_TWO_UV,
                    usage: d3d11::USAGE_DYNAMIC,
                    bind_flags: d3d11::BIND_VERTEX_BUFFER,
                    cpu_access_flags: d3d11::CPU_ACCESS_WRITE,
                    ..d3d11::BufferDesc::default()
                },
                None,
            )
        }
        .ok_or("the vertex buffer was not created")?;

        let index_buffer = unsafe {
            device.create_buffer(
                &d3d11::BufferDesc {
                    byte_width: INDEX_CAPACITY * 2,
                    usage: d3d11::USAGE_DYNAMIC,
                    bind_flags: d3d11::BIND_INDEX_BUFFER,
                    cpu_access_flags: d3d11::CPU_ACCESS_WRITE,
                    ..d3d11::BufferDesc::default()
                },
                None,
            )
        }
        .ok_or("the index buffer was not created")?;

        let constants = unsafe {
            device.create_buffer(
                &d3d11::BufferDesc {
                    byte_width: core::mem::size_of::<DrawConstants>() as u32,
                    usage: d3d11::USAGE_DYNAMIC,
                    bind_flags: d3d11::BIND_CONSTANT_BUFFER,
                    cpu_access_flags: d3d11::CPU_ACCESS_WRITE,
                    ..d3d11::BufferDesc::default()
                },
                None,
            )
        }
        .ok_or("the constant buffer was not created")?;

        let sampler = unsafe {
            device.create_sampler_state(&d3d11::SamplerDesc {
                filter: d3d11::FILTER_MIN_MAG_MIP_POINT,
                address_u: d3d11::TEXTURE_ADDRESS_WRAP,
                address_v: d3d11::TEXTURE_ADDRESS_WRAP,
                ..d3d11::SamplerDesc::default()
            })
        }
        .ok_or("the sampler was not created")?;

        let blend = unsafe { device.create_blend_state(&blended()) }
            .ok_or("the blend state was not created")?;
        let opaque = unsafe { device.create_blend_state(&unblended()) }
            .ok_or("the opaque blend state was not created")?;
        let depth_write =
            unsafe { device.create_depth_stencil_state(&d3d11::DepthStencilDesc::default()) }
                .ok_or("the depth state was not created")?;
        let read_only = d3d11::DepthStencilDesc {
            depth_write_mask: 0,
            ..d3d11::DepthStencilDesc::default()
        };
        let depth_read = unsafe { device.create_depth_stencil_state(&read_only) }
            .ok_or("the depth-read state was not created")?;

        Ok(Self {
            context,
            vertex_shader,
            pixel_shader,
            layout,
            vertex_buffer,
            index_buffer,
            constants,
            sampler,
            blend,
            opaque,
            depth_write,
            depth_read,
        })
    }

    /// Draws a frame's buckets, capturing the driver's pipeline once around the
    /// whole run.
    ///
    /// The state capture is not per draw: a flush of a dozen buckets is one
    /// interruption of the driver, not a dozen, which is the point of batching.
    /// Every piece of state is given back before this returns, whether the draws
    /// succeeded or not.
    ///
    /// # Safety
    ///
    /// Must be called from the thread that owns the device context, with the
    /// driver's render targets and viewport current.
    pub unsafe fn draw_all(&self, draws: &[Draw<'_>], settings: &Settings) -> Result<(), String> {
        // Cut-out buckets are drawn before blended ones, and each class keeps its
        // own submission order.
        //
        // A cut-out page writes depth and a blended page does not, so a blended
        // layer drawn before the opaque surface behind it would not be composited
        // onto that surface: the depth buffer would still hold its clear value, the
        // opaque triangle would pass the depth test and replace the colour. Opaque
        // geometry is order-free among itself, which is exactly why taking it first
        // is safe; the blended buckets keep the order the engine submitted them in.
        let mut ordered: Vec<Draw<'_>> = draws.to_vec();
        ordered.sort_by_key(|draw| match draw.bucket.key().class {
            Class::Cutout => 0,
            Class::Blended => 1,
        });
        let draws = ordered.as_slice();
        let mut drawn = 0_usize;
        for draw in draws {
            self.check(draw.bucket)?;
            drawn += 1;
        }
        if drawn == 0 {
            return Ok(());
        }
        let saved = unsafe { State::capture(self.context) };
        // The run is a separate function so the capture is given back on every
        // path, including a failed map in the middle of the batch: an early
        // return here would leak the references `capture` took and leave our
        // bindings in the driver's context.
        let result = unsafe { self.run(draws, settings) };
        unsafe { saved.restore(self.context) };
        result
    }

    /// Draws every bucket of a prepared run. The caller owns the state capture.
    unsafe fn run(&self, draws: &[Draw<'_>], settings: &Settings) -> Result<(), String> {
        for draw in draws {
            unsafe {
                self.upload(draw.bucket)?;
                self.upload_constants(settings, draw.bucket.key().class);
                self.context.ia_set_input_layout(self.layout);
                self.context
                    .ia_set_vertex_buffer(self.vertex_buffer, draw.bucket.stride(), 0);
                self.context
                    .ia_set_index_buffer(self.index_buffer, d3d11::format::R16_UINT, 0);
                self.context.ia_set_topology(d3d11::TOPOLOGY_TRIANGLES);
                self.context.vs_set_shader(self.vertex_shader);
                self.context.ps_set_shader(self.pixel_shader);
                self.context.vs_set_constant_buffer(self.constants);
                self.context.ps_set_constant_buffer(self.constants);
                self.context.ps_set_shader_resource(draw.page);
                self.context.ps_set_sampler(self.sampler);
                // The class decides both states: a cut-out page discards its
                // transparent pixels and writes depth like the plug-in's own
                // alpha test does, a blended page keeps its order and leaves
                // depth alone so the surfaces behind it survive.
                self.context
                    .om_set_blend_state(self.blend(draw.bucket.key().class));
                self.context
                    .om_set_depth_stencil_state(self.depth(draw.bucket.key().class));
                self.context
                    .draw_indexed(draw.bucket.indices().len() as u32, 0, 0);
            }
        }
        Ok(())
    }

    /// Rejects a bucket the buffers cannot hold, before any state is touched.
    fn check(&self, bucket: &Bucket) -> Result<(), String> {
        if bucket.indices().is_empty() || bucket.vertices().is_empty() {
            return Err("the bucket holds no geometry".to_owned());
        }
        let count = bucket.vertex_count();
        if count > VERTEX_CAPACITY as usize || bucket.indices().len() > INDEX_CAPACITY as usize {
            return Err(format!(
                "bucket of {count} vertices and {} indices exceeds the buffers",
                bucket.indices().len()
            ));
        }
        if let Some(index) = bucket
            .indices()
            .iter()
            .find(|index| **index > u32::from(u16::MAX))
        {
            return Err(format!(
                "index {index} of {} does not fit the 16-bit index buffer",
                bucket.indices().len()
            ));
        }
        Ok(())
    }

    /// The blend state one class draws with.
    fn blend(&self, class: Class) -> Com {
        match class {
            Class::Blended => self.blend,
            Class::Cutout => self.opaque,
        }
    }

    /// The depth-stencil state one class draws with.
    fn depth(&self, class: Class) -> Com {
        match class {
            Class::Blended => self.depth_read,
            Class::Cutout => self.depth_write,
        }
    }

    unsafe fn upload(&self, bucket: &Bucket) -> Result<(), String> {
        let mapped = unsafe {
            self.context
                .map(self.vertex_buffer, 0, d3d11::MAP_WRITE_DISCARD)
        }
        .ok_or("the vertex buffer could not be mapped")?;
        unsafe {
            core::ptr::copy_nonoverlapping(
                bucket.vertices().as_ptr(),
                mapped.data,
                bucket.vertices().len(),
            )
        };
        unsafe { self.context.unmap(self.vertex_buffer, 0) };

        let mapped = unsafe {
            self.context
                .map(self.index_buffer, 0, d3d11::MAP_WRITE_DISCARD)
        }
        .ok_or("the index buffer could not be mapped")?;
        unsafe {
            let destination = mapped.data.cast::<u16>();
            for (offset, index) in bucket.indices().iter().enumerate() {
                destination.add(offset).write(*index as u16);
            }
        };
        unsafe { self.context.unmap(self.index_buffer, 0) };
        Ok(())
    }

    fn upload_constants(&self, settings: &Settings, class: Class) {
        // A cut-out page is drawn with the alpha test the shader emulates; a
        // blended page keeps every pixel the texture has.
        let cutout = match class {
            Class::Cutout => Some(CUTOUT_REFERENCE),
            Class::Blended => None,
        };
        let target = settings.target;
        let fog = settings.fog;
        let constants = DrawConstants {
            target: [
                target.width,
                target.height,
                1.0 / target.width,
                1.0 / target.height,
            ],
            fog_colour: [
                fog.map_or(0.0, |colour| colour[0]),
                fog.map_or(0.0, |colour| colour[1]),
                fog.map_or(0.0, |colour| colour[2]),
                if fog.is_some() { 1.0 } else { 0.0 },
            ],
            cutout: [
                cutout.unwrap_or(0.0),
                0.0,
                0.0,
                if cutout.is_some() { 1.0 } else { 0.0 },
            ],
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&raw const constants).cast::<u8>(),
                core::mem::size_of::<DrawConstants>(),
            )
        };
        // A dynamic constant buffer is written by mapping it, like the vertex and
        // index buffers.
        unsafe {
            if let Some(mapped) = self
                .context
                .map(self.constants, 0, d3d11::MAP_WRITE_DISCARD)
            {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.data, bytes.len());
                self.context.unmap(self.constants, 0);
            }
        }
    }

    /// Releases every object the pipeline created.
    ///
    /// # Safety
    ///
    /// The pipeline must not be used afterwards. The accelerated path calls this
    /// when the device is replaced by a second `THRASH_opendll` or a video-mode
    /// change; the headless test also gives its objects back this way.
    pub unsafe fn release(&self) {
        for object in [
            self.vertex_shader,
            self.pixel_shader,
            self.layout,
            self.vertex_buffer,
            self.index_buffer,
            self.constants,
            self.sampler,
            self.blend,
            self.opaque,
            self.depth_write,
            self.depth_read,
        ] {
            unsafe { object.release() };
        }
    }
}

/// The blend state the accelerated path draws with: source alpha over the
/// destination's inverse.
fn blended() -> d3d11::BlendDesc {
    let mut targets = [d3d11::RenderTargetBlend::default(); 8];
    targets[0] = d3d11::RenderTargetBlend {
        blend_enable: 1,
        src_blend: d3d11::BLEND_SRC_ALPHA,
        dest_blend: d3d11::BLEND_INV_SRC_ALPHA,
        blend_op: d3d11::BLEND_OP_ADD,
        src_blend_alpha: d3d11::BLEND_SRC_ALPHA,
        dest_blend_alpha: d3d11::BLEND_INV_SRC_ALPHA,
        blend_op_alpha: d3d11::BLEND_OP_ADD,
        write_mask: d3d11::COLOR_WRITE_ALL,
    };
    d3d11::BlendDesc {
        alpha_to_coverage: 0,
        independent_blend: 0,
        targets,
    }
}

/// The blend state a cut-out page draws with: blending off, every channel
/// written as it was sampled.
fn unblended() -> d3d11::BlendDesc {
    let mut targets = [d3d11::RenderTargetBlend::default(); 8];
    targets[0] = d3d11::RenderTargetBlend {
        blend_enable: 0,
        src_blend: d3d11::BLEND_ONE,
        dest_blend: d3d11::BLEND_ZERO,
        blend_op: d3d11::BLEND_OP_ADD,
        src_blend_alpha: d3d11::BLEND_ONE,
        dest_blend_alpha: d3d11::BLEND_ZERO,
        blend_op_alpha: d3d11::BLEND_OP_ADD,
        write_mask: d3d11::COLOR_WRITE_ALL,
    };
    d3d11::BlendDesc {
        alpha_to_coverage: 0,
        independent_blend: 0,
        targets,
    }
}

/// The pipeline state one draw has to give back.
struct State {
    layout: Com,
    vertex_buffer: Com,
    vertex_stride: u32,
    vertex_offset: u32,
    index_buffer: Com,
    index_format: u32,
    index_offset: u32,
    topology: u32,
    vertex_shader: Com,
    vertex_constants: Com,
    pixel_shader: Com,
    pixel_constants: Com,
    shader_resource: Com,
    sampler: Com,
    blend: Com,
    blend_factor: [f32; 4],
    blend_mask: u32,
    depth_stencil: Com,
    stencil_reference: u32,
}

impl State {
    /// Reads the bindings our draw overwrites. Each object comes back with a
    /// reference that `restore` gives up again.
    unsafe fn capture(context: Com) -> Self {
        let (vertex_buffer, vertex_stride, vertex_offset) =
            unsafe { context.ia_get_vertex_buffer() };
        let (index_buffer, index_format, index_offset) = unsafe { context.ia_get_index_buffer() };
        let (blend, blend_factor, blend_mask) = unsafe { context.om_get_blend_state() };
        let (depth_stencil, stencil_reference) = unsafe { context.om_get_depth_stencil_state() };
        Self {
            layout: unsafe { context.ia_get_input_layout() },
            vertex_buffer,
            vertex_stride,
            vertex_offset,
            index_buffer,
            index_format,
            index_offset,
            topology: unsafe { context.ia_get_topology() },
            vertex_shader: unsafe { context.vs_get_shader() },
            vertex_constants: unsafe { context.vs_get_constant_buffer() },
            pixel_shader: unsafe { context.ps_get_shader() },
            pixel_constants: unsafe { context.ps_get_constant_buffer() },
            shader_resource: unsafe { context.ps_get_shader_resource() },
            sampler: unsafe { context.ps_get_sampler() },
            blend,
            blend_factor,
            blend_mask,
            depth_stencil,
            stencil_reference,
        }
    }

    unsafe fn restore(self, context: Com) {
        unsafe {
            context.ia_set_input_layout(self.layout);
            context.ia_set_vertex_buffer(
                self.vertex_buffer,
                self.vertex_stride,
                self.vertex_offset,
            );
            context.ia_set_index_buffer(self.index_buffer, self.index_format, self.index_offset);
            context.ia_set_topology(self.topology);
            context.vs_set_shader(self.vertex_shader);
            context.vs_set_constant_buffer(self.vertex_constants);
            context.ps_set_shader(self.pixel_shader);
            context.ps_set_constant_buffer(self.pixel_constants);
            context.ps_set_shader_resource(self.shader_resource);
            context.ps_set_sampler(self.sampler);
            context.om_set_blend_state_with(self.blend, self.blend_factor, self.blend_mask);
            context.om_set_depth_stencil_state_with(self.depth_stencil, self.stencil_reference);
        }
        for object in [
            self.layout,
            self.vertex_buffer,
            self.index_buffer,
            self.vertex_shader,
            self.vertex_constants,
            self.pixel_shader,
            self.pixel_constants,
            self.shader_resource,
            self.sampler,
            self.blend,
            self.depth_stencil,
        ] {
            unsafe { object.release() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::batch::{Batcher, Key};
    use crate::render::calls::{self, Batch, Topology};
    use crate::render::reference::{self, Page, Triangle};
    use crate::render::vertex::{Target, Vertex};

    /// Logical frame the headless scene is authored in.
    const WIDTH: u32 = 64;
    const HEIGHT: u32 = 64;

    // Byte-exact values, so the clear in the device and the reference agree to the
    // last bit and only the drawing can differ.
    const BACKGROUND: [f32; 4] = [26.0 / 255.0, 51.0 / 255.0, 76.0 / 255.0, 1.0];
    const FOG: [f32; 3] = [191.0 / 255.0, 64.0 / 255.0, 32.0 / 255.0];

    struct Device {
        device: Com,
        context: Com,
    }

    impl Device {
        /// A WARP device: no GPU, no display, no game.
        fn warp() -> Self {
            use core::ffi::c_void;
            unsafe extern "system" {
                fn LoadLibraryA(name: *const u8) -> *mut c_void;
                fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
            }
            let module = unsafe { LoadLibraryA(c"d3d11.dll".as_ptr().cast()) };
            assert!(!module.is_null(), "d3d11.dll is not available");
            let address = unsafe { GetProcAddress(module, c"D3D11CreateDevice".as_ptr().cast()) };
            assert!(!address.is_null(), "D3D11CreateDevice is not exported");
            let create: d3d11::CreateDeviceFn = unsafe { core::mem::transmute(address) };

            let levels = [0xB000_u32, 0xA100, 0xA000];
            let mut device = Com::NULL;
            let mut level = 0_u32;
            let mut context = Com::NULL;
            let result = unsafe {
                create(
                    core::ptr::null_mut(),
                    d3d11::DRIVER_TYPE_WARP,
                    core::ptr::null_mut(),
                    0,
                    levels.as_ptr(),
                    levels.len() as u32,
                    d3d11::SDK_VERSION,
                    &mut device.0,
                    &mut level,
                    &mut context.0,
                )
            };
            assert_eq!(result, d3d11::S_OK, "WARP device creation failed");
            Self { device, context }
        }

        fn texture(&self, desc: &d3d11::Texture2DDesc, pixels: Option<&[u8]>) -> Com {
            // A single-sample texture: D3D11 rejects a sample count of zero.
            let desc = d3d11::Texture2DDesc {
                sample: d3d11::SampleDesc {
                    count: 1,
                    quality: 0,
                },
                ..*desc
            };
            let init = pixels.map(|pixels| d3d11::SubresourceData {
                data: pixels.as_ptr(),
                pitch: desc.width * 4,
                slice_pitch: 0,
            });
            unsafe { self.device.create_texture_2d(&desc, init.as_ref()) }.expect("texture")
        }
    }

    /// The render target, its views and the readback staging copy.
    struct Frame {
        colour: Com,
        colour_view: Com,
        depth: Com,
        depth_view: Com,
        staging: Com,
    }

    impl Frame {
        fn new(device: &Device) -> Self {
            let colour = device.texture(
                &d3d11::Texture2DDesc {
                    width: WIDTH,
                    height: HEIGHT,
                    mip_levels: 1,
                    array_size: 1,
                    format: d3d11::format::B8G8R8A8_UNORM,
                    usage: d3d11::USAGE_DEFAULT,
                    bind_flags: d3d11::BIND_RENDER_TARGET,
                    ..d3d11::Texture2DDesc::default()
                },
                None,
            );
            let colour_view = unsafe {
                device
                    .device
                    .create_render_target_view(colour, core::ptr::null())
            }
            .expect("render target view");
            let depth = device.texture(
                &d3d11::Texture2DDesc {
                    width: WIDTH,
                    height: HEIGHT,
                    mip_levels: 1,
                    array_size: 1,
                    format: d3d11::format::D24_UNORM_S8_UINT,
                    usage: d3d11::USAGE_DEFAULT,
                    bind_flags: d3d11::BIND_DEPTH_STENCIL,
                    ..d3d11::Texture2DDesc::default()
                },
                None,
            );
            let depth_view = unsafe {
                device
                    .device
                    .create_depth_stencil_view(depth, core::ptr::null())
            }
            .expect("depth stencil view");
            let staging = device.texture(
                &d3d11::Texture2DDesc {
                    width: WIDTH,
                    height: HEIGHT,
                    mip_levels: 1,
                    array_size: 1,
                    format: d3d11::format::B8G8R8A8_UNORM,
                    usage: d3d11::USAGE_STAGING,
                    cpu_access_flags: d3d11::CPU_ACCESS_READ,
                    ..d3d11::Texture2DDesc::default()
                },
                None,
            );
            Self {
                colour,
                colour_view,
                depth,
                depth_view,
                staging,
            }
        }

        fn begin(&self, context: Com) {
            unsafe {
                let viewport = [d3d11::Viewport {
                    top_left_x: 0.0,
                    top_left_y: 0.0,
                    width: WIDTH as f32,
                    height: HEIGHT as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }];
                context.rs_set_viewports(&viewport);
                context.om_set_render_target(self.colour_view, self.depth_view);
                context.clear_render_target(self.colour_view, BACKGROUND);
                context.clear_depth(self.depth_view, 1.0);
            }
        }

        /// Copies the render target out and returns it as `[b, g, r, a]` rows.
        fn read(&self, context: Com) -> Vec<[u8; 4]> {
            unsafe {
                context.copy_resource(self.staging, self.colour);
                let mapped = context
                    .map(self.staging, 0, d3d11::MAP_READ)
                    .expect("the staging texture maps");
                let mut pixels = Vec::with_capacity((WIDTH * HEIGHT) as usize);
                for row in 0..HEIGHT {
                    let line = core::slice::from_raw_parts(
                        mapped.data.add((row * mapped.row_pitch) as usize),
                        (WIDTH * 4) as usize,
                    );
                    for texel in line.as_chunks::<4>().0 {
                        pixels.push(*texel);
                    }
                }
                context.unmap(self.staging, 0);
                pixels
            }
        }

        fn release(&self) {
            for object in [
                self.colour,
                self.colour_view,
                self.depth,
                self.depth_view,
                self.staging,
            ] {
                unsafe { object.release() };
            }
        }
    }

    #[test]
    #[ignore = "requires an independently captured local track CRP"]
    fn immutable_world_buffers_round_trip_via_warp() {
        use nfs5_custom_tracks_core::static_world::{StaticVertex, StaticWorld};
        let path = std::env::var_os("NFS5_REFERENCE_CRP").expect("NFS5_REFERENCE_CRP");
        let file = std::fs::read(path).unwrap();
        let world = StaticWorld::prepare(1, &file).unwrap();
        let device = Device::warp();
        // The serialized layout is explicit. Never upload padding or native
        // pointers, and do not reinterpret the fourth position word as W.
        let mut vertices = Vec::with_capacity(std::mem::size_of_val(world.vertices()));
        for v in world.vertices() {
            for word in v.position.into_iter().chain(v.uv).chain([v.diffuse]) {
                vertices.extend_from_slice(&word.to_le_bytes());
            }
        }
        let mut indices = Vec::with_capacity(std::mem::size_of_val(world.indices()));
        for i in world.indices() {
            indices.extend_from_slice(&i.to_le_bytes());
        }
        assert_eq!(size_of::<StaticVertex>(), 28);
        for (contents, binding) in [
            (&vertices, d3d11::BIND_VERTEX_BUFFER),
            (&indices, d3d11::BIND_INDEX_BUFFER),
        ] {
            let byte_width = u32::try_from(contents.len()).unwrap();
            let imm = d3d11::BufferDesc {
                byte_width,
                usage: d3d11::USAGE_IMMUTABLE,
                bind_flags: binding,
                ..Default::default()
            };
            let staging = d3d11::BufferDesc {
                byte_width,
                usage: d3d11::USAGE_STAGING,
                cpu_access_flags: d3d11::CPU_ACCESS_READ,
                ..Default::default()
            };
            let data = d3d11::SubresourceData {
                data: contents.as_ptr(),
                ..Default::default()
            };
            unsafe {
                let uploaded = device.device.create_buffer(&imm, Some(&data)).unwrap();
                let readback = device.device.create_buffer(&staging, None).unwrap();
                device.context.copy_resource(readback, uploaded);
                let mapped = device.context.map(readback, 0, d3d11::MAP_READ).unwrap();
                let exact = core::slice::from_raw_parts(mapped.data, contents.len()) == contents;
                device.context.unmap(readback, 0);
                readback.release();
                uploaded.release();
                assert!(exact);
            }
        }
    }

    #[cfg(target_arch = "x86")]
    #[test]
    fn captured_track_page_upload_uses_valid_d3d11_descriptor() {
        let device = Device::warp();
        let pixels = [0x10, 0x20, 0x30, 0xff].repeat(4);
        let desc = d3d11::Texture2DDesc {
            width: 2,
            height: 2,
            mip_levels: 1,
            array_size: 1,
            format: d3d11::format::B8G8R8A8_UNORM,
            usage: d3d11::USAGE_IMMUTABLE,
            bind_flags: d3d11::BIND_SHADER_RESOURCE,
            ..d3d11::Texture2DDesc::default()
        };
        let data = d3d11::SubresourceData {
            data: pixels.as_ptr(),
            pitch: 8,
            slice_pitch: 0,
        };
        unsafe {
            assert!(
                device
                    .device
                    .create_texture_2d(&desc, Some(&data))
                    .is_none()
            );
            let (texture, view) =
                crate::render::shims::create_page_texture(device.device, 2, 2, &pixels)
                    .expect("runtime descriptor creates a texture and view");
            view.release();
            texture.release();
            device.context.release();
            device.device.release();
        }
    }

    /// A page whose texels are distinct so a wrong coordinate is caught.
    fn page(device: &Device) -> (Com, Page) {
        let texels: Vec<[u8; 4]> = (0..16)
            .map(|index| {
                let quadrant = index % 4;
                [
                    40 + quadrant as u8 * 40,
                    200 - quadrant as u8 * 40,
                    30 + quadrant as u8 * 20,
                    255,
                ]
            })
            .collect();
        let mut flat = Vec::with_capacity(64);
        for texel in &texels {
            flat.extend_from_slice(texel);
        }
        let texture = device.texture(
            &d3d11::Texture2DDesc {
                width: 4,
                height: 4,
                mip_levels: 1,
                array_size: 1,
                format: d3d11::format::R8G8B8A8_UNORM,
                usage: d3d11::USAGE_IMMUTABLE,
                bind_flags: d3d11::BIND_SHADER_RESOURCE,
                ..d3d11::Texture2DDesc::default()
            },
            Some(&flat),
        );
        let view = unsafe {
            device
                .device
                .create_shader_resource_view(texture, core::ptr::null())
        }
        .expect("shader resource view");
        unsafe { texture.release() };
        (
            view,
            Page {
                width: 4,
                height: 4,
                texels,
            },
        )
    }

    /// Writes one little-endian `f32` into a vertex image.
    fn put(bytes: &mut [u8], offset: u32, value: f32) {
        bytes[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn vertex(x: f32, y: f32, z: f32, uv: [f32; 2], diffuse: u32, fog: u8) -> Vec<u8> {
        let mut bytes = vec![0_u8; vertex::STRIDE_TWO_UV as usize];
        put(&mut bytes, vertex::OFFSET_X, x);
        put(&mut bytes, vertex::OFFSET_Y, y);
        put(&mut bytes, vertex::OFFSET_Z, z);
        put(&mut bytes, vertex::OFFSET_RHW, 1.0);
        bytes[vertex::OFFSET_DIFFUSE as usize..vertex::OFFSET_DIFFUSE as usize + 4]
            .copy_from_slice(&diffuse.to_le_bytes());
        bytes[vertex::OFFSET_SPECULAR as usize..vertex::OFFSET_SPECULAR as usize + 4]
            .copy_from_slice(&(u32::from(fog) << 24).to_le_bytes());
        put(&mut bytes, vertex::OFFSET_U0, uv[0]);
        put(&mut bytes, vertex::OFFSET_V0, uv[1]);
        put(&mut bytes, vertex::OFFSET_U1, 0.0);
        put(&mut bytes, vertex::OFFSET_V1, 0.0);
        bytes
    }

    /// A triangle in screen space, as the engine would submit it.
    struct Scene(Vec<Vec<u8>>);

    impl Scene {
        fn vertices(&self) -> Vec<u8> {
            self.0.concat()
        }

        fn batch(&self) -> Batch {
            let vertices = self.vertices();
            Batch::from_submission(Topology::Mesh, 1, &vertices, vertex::STRIDE_TWO_UV, None)
                .expect("the triangle expands")
        }

        fn triangle(&self) -> Triangle {
            Triangle([
                Vertex::decode(&self.0[0], vertex::STRIDE_TWO_UV).expect("vertex"),
                Vertex::decode(&self.0[1], vertex::STRIDE_TWO_UV).expect("vertex"),
                Vertex::decode(&self.0[2], vertex::STRIDE_TWO_UV).expect("vertex"),
            ])
        }
    }

    /// The key a test frame's geometry is filed under.
    fn key(page: u32, class: Class) -> Key {
        Key {
            page,
            class,
            clip: [0, 0, WIDTH as i32, HEIGHT as i32],
        }
    }

    /// Runs submissions through the batcher the loader uses, and returns the
    /// buckets they became.
    ///
    /// Going through the batcher rather than building a bucket directly is the
    /// point: the pixel test then covers the bucketing the frame really uses.
    fn buckets(submissions: &[(u32, Class, &Scene)]) -> Vec<Bucket> {
        let mut batcher = Batcher::new(
            crate::render::batch::DEFAULT_VERTEX_CAPACITY,
            crate::render::batch::DEFAULT_INDEX_CAPACITY,
        );
        let mut ready = Vec::new();
        for (page, class, scene) in submissions {
            ready.extend(batcher.push(key(*page, *class), &scene.batch()).ready);
        }
        ready.extend(batcher.flush());
        ready
    }

    fn two_triangles() -> (Scene, Scene) {
        (
            Scene(vec![
                vertex(4.37, 4.71, 0.4, [0.1, 0.2], 0xC0_FF_FF_FF, 200),
                vertex(40.63, 8.19, 0.4, [0.9, 0.15], 0xC0_FF_FF_FF, 200),
                vertex(12.91, 44.13, 0.4, [0.25, 0.95], 0xC0_FF_FF_FF, 200),
            ]),
            Scene(vec![
                vertex(20.27, 20.53, 0.2, [0.5, 0.5], 0xE0_80_FF_40, 60),
                vertex(58.71, 26.93, 0.2, [0.75, 0.0], 0xE0_80_FF_40, 60),
                vertex(30.43, 58.37, 0.2, [0.0, 0.75], 0xE0_80_FF_40, 60),
            ]),
        )
    }

    #[test]
    fn two_triangles_over_a_background_match_the_cpu_reference() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, page_pixels) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        let (first, second) = two_triangles();
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).expect("target"),
            fog: Some(FOG),
        };

        // One blended bucket per page: the two submissions are different keys, so
        // the second blends over the first in submission order.
        let buckets = buckets(&[(2, Class::Blended, &first), (3, Class::Blended, &second)]);
        assert_eq!(buckets.len(), 2, "two pages never share a bucket here");

        target.begin(device.context);
        let draws: Vec<Draw<'_>> = buckets
            .iter()
            .map(|bucket| Draw { page: view, bucket })
            .collect();
        unsafe {
            pipeline
                .draw_all(&draws, &settings)
                .expect("the draw succeeds");
        }
        let rendered = target.read(device.context);

        let expected = reference::render(
            WIDTH,
            HEIGHT,
            BACKGROUND,
            &[
                (first.triangle(), Class::Blended),
                (second.triangle(), Class::Blended),
            ],
            &settings,
            &page_pixels,
        );

        let mut worst = 0_i32;
        let mut differing = 0_usize;
        for (index, (actual, wanted)) in rendered.iter().zip(&expected).enumerate() {
            for channel in 0..4 {
                let difference =
                    i32::from(actual[channel]).abs_diff(i32::from(wanted[channel])) as i32;
                if difference > 1 {
                    differing += 1;
                    if differing < 8 {
                        eprintln!(
                            "pixel {} ({}, {}): channel {channel} is {} not {}",
                            index,
                            index as u32 % WIDTH,
                            index as u32 / WIDTH,
                            actual[channel],
                            wanted[channel]
                        );
                    }
                }
                worst = worst.max(difference);
            }
        }
        assert_eq!(
            differing, 0,
            "the accelerated path differs from the CPU reference in {differing} channel(s); \
             worst channel difference {worst}"
        );

        // The scene must actually exercise something: the background survives in
        // some pixels and the triangles cover others.
        let background = reference::to_unorm(BACKGROUND);
        let covered = rendered
            .iter()
            .filter(|pixel| **pixel != background)
            .count();
        assert!(
            covered > (WIDTH * HEIGHT / 4) as usize,
            "only {covered} of {} pixels were drawn",
            WIDTH * HEIGHT
        );
        let background_left = rendered
            .iter()
            .filter(|pixel| **pixel == background)
            .count();
        assert!(background_left > 0, "the background must still be visible");

        unsafe {
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn static_world_projection_renders_the_same_scene_in_two_views() {
        use nfs5_custom_tracks_core::static_projection::StaticProjection;

        let device = Device::warp();
        let target = Frame::new(&device);
        let (page, _) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.unwrap();
        let scissor = unsafe {
            device
                .device
                .create_rasterizer_state(&d3d11::RasterizerDesc {
                    fill_mode: 3, // D3D11_FILL_SOLID
                    cull_mode: 3, // D3D11_CULL_BACK
                    depth_clip_enable: 1,
                    scissor_enable: 1,
                    ..Default::default()
                })
        }
        .unwrap();
        let bytecode = shader::static_vertex().unwrap();
        let layout = [
            (
                shader::SEMANTIC_POSITION,
                d3d11::format::R32G32B32A32_FLOAT,
                0,
            ),
            (shader::SEMANTIC_UV0, d3d11::format::R32G32_FLOAT, 16),
            (shader::SEMANTIC_DIFFUSE, d3d11::format::B8G8R8A8_UNORM, 24),
        ]
        .map(|(name, format, at)| d3d11::InputElement {
            semantic_name: name.as_ptr(),
            format,
            aligned_byte_offset: at,
            ..Default::default()
        });
        let (shader, layout) = unsafe {
            (
                device.device.create_vertex_shader(&bytecode).unwrap(),
                device
                    .device
                    .create_input_layout(&layout, &bytecode)
                    .unwrap(),
            )
        };
        let immutable = |data: &[u8], bind_flags| unsafe {
            device
                .device
                .create_buffer(
                    &d3d11::BufferDesc {
                        byte_width: data.len().try_into().unwrap(),
                        usage: d3d11::USAGE_IMMUTABLE,
                        bind_flags,
                        ..Default::default()
                    },
                    Some(&d3d11::SubresourceData {
                        data: data.as_ptr(),
                        ..Default::default()
                    }),
                )
                .unwrap()
        };
        let positions = [
            [-3.5f32, -2.0, 6.0, 1.0],
            [3.2, -2.0, 8.0, 1.0],
            [-1.0, 3.8, 11.0, 1.0],
        ];
        let uv = [[0.10f32, 0.2], [0.9, 0.15], [0.25, 0.95]];
        let tint = [0xff_ff_ff_ffu32, 0xff_ac_e4_92, 0xff_ae_80_ff];
        let packed = (0..3)
            .flat_map(|i| {
                positions[i]
                    .into_iter()
                    .chain(uv[i])
                    .flat_map(f32::to_le_bytes)
                    .chain(tint[i].to_le_bytes())
            })
            .collect::<Vec<_>>();
        let storage = immutable(&packed, d3d11::BIND_VERTEX_BUFFER);
        let order = immutable(&[0, 0, 1, 0, 2, 0], d3d11::BIND_INDEX_BUFFER);
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).unwrap(),
            fog: None,
        };
        for mirror in [false, true] {
            let camera = [
                [if mirror { -1.0 } else { 1.0 }, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [if mirror { 0.5 } else { 0.0 }, 0.0, 0.0, 1.0],
            ];
            let scale = if mirror {
                [22.0, 20.0, 1.0001]
            } else {
                [32.0, 32.0, 1.0001]
            };
            let center = if mirror {
                [33.1, 18.3, -1.0]
            } else {
                [31.7, 30.9, -0.15]
            };
            let view = StaticProjection::new(camera, scale, center, 0.0).unwrap();
            let constants_data = view
                .clip_rows(WIDTH, HEIGHT)
                .unwrap()
                .into_iter()
                .flatten()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>();
            let constants = immutable(&constants_data, d3d11::BIND_CONSTANT_BUFFER);
            let scene = Scene(
                (0..3)
                    .map(|i| {
                        let [x, y, z, rhw] = view.staged(positions[i]).unwrap();
                        let mut out = vertex(x as f32, y as f32, z as f32, uv[i], tint[i], 255);
                        put(&mut out, vertex::OFFSET_RHW, rhw as f32);
                        out
                    })
                    .collect(),
            );
            let order = if mirror {
                immutable(&[0, 0, 2, 0, 1, 0], d3d11::BIND_INDEX_BUFFER)
            } else {
                order
            };
            let baseline = if mirror {
                Scene(vec![
                    scene.0[0].clone(),
                    scene.0[2].clone(),
                    scene.0[1].clone(),
                ])
            } else {
                scene
            };
            let key = Class::Cutout;
            let bins = buckets(&[(1, key, &baseline)]);
            target.begin(device.context);
            unsafe {
                pipeline
                    .draw_all(
                        &[Draw {
                            page,
                            bucket: &bins[0],
                        }],
                        &settings,
                    )
                    .unwrap()
            };
            let mut expected = target.read(device.context);
            let mut masked = 0;
            let rect = [24, 5, 37, 26];
            if mirror {
                for (i, color) in expected.iter_mut().enumerate() {
                    let x = (i % WIDTH as usize) as i32;
                    let y = (i / WIDTH as usize) as i32;
                    if !(rect[0]..rect[2]).contains(&x) || !(rect[1]..rect[3]).contains(&y) {
                        masked += usize::from(*color != reference::to_unorm(BACKGROUND));
                        *color = reference::to_unorm(BACKGROUND);
                    }
                }
                assert!(masked > 10, "mirror scissor must cut visible geometry");
            }

            target.begin(device.context);
            pipeline.upload_constants(&settings, key);
            unsafe {
                if mirror {
                    device.context.rs_set_scissor_rect(rect);
                    device.context.rs_set_state(scissor);
                }
                // Bind a material independently of the vertex route. The
                // indexed route must consume it without rebinding it.
                device.context.ps_set_shader(pipeline.pixel_shader);
                device.context.ps_set_constant_buffer(pipeline.constants);
                device.context.ps_set_shader_resource(page);
                device.context.ps_set_sampler(pipeline.sampler);
                device.context.om_set_blend_state(pipeline.blend(key));
                device
                    .context
                    .om_set_depth_stencil_state(pipeline.depth(key));
                let saved = State::capture(device.context);
                device.context.ia_set_input_layout(layout);
                device.context.ia_set_vertex_buffer(storage, 28, 0);
                device
                    .context
                    .ia_set_index_buffer(order, d3d11::format::R16_UINT, 0);
                device.context.ia_set_topology(d3d11::TOPOLOGY_TRIANGLES);
                device.context.vs_set_shader(shader);
                device.context.vs_set_constant_buffer(constants);
                device.context.draw_indexed(3, 0, 0);
                saved.restore(device.context);
                let rs = device.context.rs_get_state();
                assert_eq!(rs, if mirror { scissor } else { Com::NULL });
                rs.release();
                let bound_page = device.context.ps_get_shader_resource();
                assert_eq!(bound_page, page);
                bound_page.release();
                device.context.rs_set_state(Com::NULL);
            }
            let actual = target.read(device.context);
            assert!(
                actual
                    .iter()
                    .filter(|&&c| c != reference::to_unorm(BACKGROUND))
                    .count()
                    > 25
            );
            let different = actual
                .iter()
                .zip(expected)
                .filter(|(a, b)| a.iter().zip(b).any(|(&a, &b)| a.abs_diff(b) > 1))
                .count();
            assert!(
                different <= 2,
                "mirror={mirror} differing pixels={different}"
            );
            unsafe {
                constants.release();
                if mirror {
                    order.release();
                }
            }
        }
        unsafe {
            order.release();
            scissor.release();
            storage.release();
            layout.release();
            shader.release();
            pipeline.release();
            page.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    #[cfg(target_arch = "x86")]
    #[ignore = "requires a SHA-256-verified reference dx11z.dll in NFS5_REFERENCE_DX11"]
    fn immutable_vertices_match_the_actual_stock_material_stage() {
        use nfs5_custom_tracks_core::static_projection::StaticProjection;
        let path = std::env::var("NFS5_REFERENCE_DX11").expect("checked reference driver");
        assert!(super::super::append_shadow::reference_file(&path));
        let (stock_vs, stock_ps) = shader::stock_reference(&std::fs::read(path).unwrap()).unwrap();
        let device = Device::warp();
        let target = Frame::new(&device);
        let (texture, _) = page(&device);
        let ctx = device.context;
        let mk_layout = |bytecode: &[u8], world: bool| {
            let rgba = if world {
                d3d11::format::B8G8R8A8_UNORM
            } else {
                d3d11::format::R8G8B8A8_UNORM
            };
            let mut fields = vec![
                (
                    shader::SEMANTIC_POSITION,
                    d3d11::format::R32G32B32A32_FLOAT,
                    0,
                    0,
                ),
                (
                    shader::SEMANTIC_DIFFUSE,
                    rgba,
                    if world { 24 } else { 16 },
                    0,
                ),
                (
                    shader::SEMANTIC_UV0,
                    d3d11::format::R32G32_FLOAT,
                    if world { 16 } else { 24 },
                    0,
                ),
            ];
            if !world {
                fields.extend([
                    (shader::SEMANTIC_SPECULAR, rgba, 20, 1),
                    (shader::SEMANTIC_UV0, d3d11::format::R32G32_FLOAT, 32, 1),
                ]);
            }
            let fields: Vec<_> = fields
                .into_iter()
                .map(|(name, format, offset, index)| d3d11::InputElement {
                    semantic_name: name.as_ptr(),
                    format,
                    aligned_byte_offset: offset,
                    semantic_index: index,
                    ..Default::default()
                })
                .collect();
            unsafe {
                device
                    .device
                    .create_input_layout(&fields, bytecode)
                    .unwrap()
            }
        };
        let constant = |data: &[u8], bind_flags| unsafe {
            device
                .device
                .create_buffer(
                    &d3d11::BufferDesc {
                        byte_width: data.len().try_into().unwrap(),
                        usage: d3d11::USAGE_IMMUTABLE,
                        bind_flags,
                        ..Default::default()
                    },
                    Some(&d3d11::SubresourceData {
                        data: data.as_ptr(),
                        ..Default::default()
                    }),
                )
                .unwrap()
        };
        let mut constants = [0u32; 40];
        for (i, f) in [
            WIDTH as f32,
            HEIGHT as f32,
            1.0 / WIDTH as f32,
            1.0 / HEIGHT as f32,
        ]
        .into_iter()
        .enumerate()
        {
            constants[i] = f.to_bits();
        }
        // Texture modulation + alpha cutout, no fog or secondary-color use.
        constants[4..8].copy_from_slice(&[4, 0, 2, 0]);
        constants[12..16].copy_from_slice(&[4, 0, 2, 0]);
        constants[34] = 7; // >= alpha reference
        constants[35] = 1; // texture 0
        constants[36] = 0.5f32.to_bits();
        let ps_cb = constant(
            &constants
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
            d3d11::BIND_CONSTANT_BUFFER,
        );
        let pipeline = unsafe { Pipeline::new(device.device, ctx).unwrap() };
        let stock_layout = mk_layout(&stock_vs, false);
        let (native_vs, ps) = unsafe {
            (
                device.device.create_vertex_shader(&stock_vs).unwrap(),
                device.device.create_pixel_shader(&stock_ps).unwrap(),
            )
        };
        let positions = [
            [-3.5f32, -2.0, 6.0, 1.0],
            [3.2, -2.0, 8.0, 1.0],
            [-1.0, 3.8, 11.0, 1.0],
        ];
        let uv = [[0.10f32, 0.2], [0.9, 0.15], [0.25, 0.95]];
        let tint = [0xff_ff_ff_ffu32, 0xff_ac_e4_92, 0xff_ae_80_ff];
        for mirror in [false, true] {
            let camera = [
                [if mirror { -1.0 } else { 1.0 }, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [if mirror { 0.5 } else { 0.0 }, 0.0, 0.0, 1.0],
            ];
            let projection = StaticProjection::new(
                camera,
                if mirror {
                    [22.0, 20.0, 1.0001]
                } else {
                    [32.0, 32.0, 1.0001]
                },
                if mirror {
                    [33.1, 18.3, -1.0]
                } else {
                    [31.7, 30.9, -0.15]
                },
                0.0,
            )
            .unwrap();
            let order = if mirror {
                [0, 0, 2, 0, 1, 0]
            } else {
                [0, 0, 1, 0, 2, 0]
            };
            let ib = constant(&order, d3d11::BIND_INDEX_BUFFER);
            let stock: Vec<_> = (0..3)
                .flat_map(|i| {
                    let position = projection.staged(positions[i]).unwrap().map(|f| f as f32);
                    position
                        .map(f32::to_bits)
                        .into_iter()
                        .chain([tint[i], 0])
                        .chain(uv[i].map(f32::to_bits))
                        .chain([0, 0])
                        .flat_map(u32::to_le_bytes)
                })
                .collect();
            let native_buffer = constant(&stock, d3d11::BIND_VERTEX_BUFFER);
            let world = super::super::stock_preview::fixture_candidate(
                projection,
                (0..3)
                    .map(|i| nfs5_custom_tracks_core::static_world::StaticVertex {
                        position: positions[i].map(f32::to_bits),
                        uv: uv[i].map(f32::to_bits),
                        diffuse: tint[i],
                    })
                    .collect(),
                if mirror { vec![0, 2, 1] } else { vec![0, 1, 2] },
            );
            let draw = |use_world| {
                target.begin(ctx);
                unsafe {
                    ctx.ps_set_shader(ps);
                    ctx.ps_set_constant_buffer(ps_cb);
                    ctx.ps_set_shader_resource(texture);
                    ctx.ps_set_sampler(pipeline.sampler);
                    ctx.om_set_blend_state(pipeline.opaque);
                    ctx.om_set_depth_stencil_state(pipeline.depth_write);
                    ctx.ia_set_index_buffer(ib, d3d11::format::R16_UINT, 0);
                    ctx.ia_set_topology(d3d11::TOPOLOGY_TRIANGLES);
                    ctx.ia_set_input_layout(stock_layout);
                    ctx.ia_set_vertex_buffer(native_buffer, 40, 0);
                    ctx.vs_set_shader(native_vs);
                    ctx.vs_set_constant_buffer(ps_cb);
                    if use_world {
                        let targets = [target.colour_view.0 as usize, target.depth_view.0 as usize];
                        assert!(
                            super::super::stock_preview::draw_bridge(ctx, &world, [0; 2]).is_none()
                        );
                        super::super::stock_preview::draw_bridge(ctx, &world, targets).unwrap();
                        let shader = ctx.vs_get_shader();
                        assert_eq!(shader, native_vs);
                        shader.release();
                        let (ib_after, format, _) = ctx.ia_get_index_buffer();
                        assert_eq!(ib_after, ib);
                        assert_eq!(format, d3d11::format::R16_UINT);
                        ib_after.release();
                    } else {
                        ctx.draw_indexed(3, 0, 0);
                    }
                }
                target.read(ctx)
            };
            let a = draw(false);
            let b = draw(true);
            let cache = super::super::stock_preview::cached_resources().unwrap();
            assert_eq!(draw(true), b);
            assert_eq!(super::super::stock_preview::cached_resources(), Some(cache));
            let layered = |merged| {
                target.begin(ctx);
                unsafe {
                    ctx.om_set_blend_state(pipeline.blend);
                    ctx.om_set_depth_stencil_state(pipeline.depth_read);
                    super::super::stock_preview::draw_cached_order_test(ctx, &world, merged)
                        .unwrap();
                }
                target.read(ctx)
            };
            let separate = layered(false);
            assert_ne!(separate, b, "the second layer must affect the scene");
            assert_eq!(layered(true), separate, "batch changes native draw order");
            assert!(
                a.iter()
                    .filter(|&&c| c != reference::to_unorm(BACKGROUND))
                    .count()
                    > 25
            );
            let differing = a
                .iter()
                .zip(b)
                .filter(|(p, q)| p.iter().zip(q).any(|(&x, &y)| x.abs_diff(y) > 1))
                .count();
            assert!(
                differing <= 2,
                "mirror={mirror} differing pixels={differing}"
            );
            unsafe {
                for obj in [ib, native_buffer] {
                    obj.release();
                }
            }
        }
        super::super::stock_preview::reset_gpu();
        target.release();
        unsafe {
            for obj in [stock_layout, native_vs, ps, ps_cb, texture] {
                obj.release();
            }
            pipeline.release();
            ctx.release();
            device.device.release();
        }
    }

    #[test]
    fn immutable_vertex_shader_can_feed_a_stock_signature_consumer() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (vs_code, ps_code) = shader::stock_bridge().unwrap();
        let layout = [
            (
                shader::SEMANTIC_POSITION,
                d3d11::format::R32G32B32A32_FLOAT,
                0,
            ),
            (shader::SEMANTIC_UV0, d3d11::format::R32G32_FLOAT, 16),
            (shader::SEMANTIC_DIFFUSE, d3d11::format::B8G8R8A8_UNORM, 24),
        ]
        .map(|(name, format, offset)| d3d11::InputElement {
            semantic_name: name.as_ptr(),
            format,
            aligned_byte_offset: offset,
            ..Default::default()
        });
        let immutable = |data: &[u8], bind_flags| unsafe {
            device
                .device
                .create_buffer(
                    &d3d11::BufferDesc {
                        byte_width: data.len().try_into().unwrap(),
                        usage: d3d11::USAGE_IMMUTABLE,
                        bind_flags,
                        ..Default::default()
                    },
                    Some(&d3d11::SubresourceData {
                        data: data.as_ptr(),
                        ..Default::default()
                    }),
                )
                .unwrap()
        };
        let packed = [[-4.0f32, 4.0], [4.0, 4.0], [-4.0, -4.0]]
            .into_iter()
            .flat_map(|[x, y]| {
                [x, y, 8.0, 1.0, 0.25, 0.75]
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .chain(0xff_33_55_77u32.to_le_bytes())
            })
            .collect::<Vec<_>>();
        let vb = immutable(&packed, d3d11::BIND_VERTEX_BUFFER);
        let ib = immutable(&[0, 0, 1, 0, 2, 0], d3d11::BIND_INDEX_BUFFER);
        let rows = [
            [1.0f32, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.75, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]
        .into_iter()
        .flatten()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
        let cb = immutable(&rows, d3d11::BIND_CONSTANT_BUFFER);
        let ctx = device.context;
        target.begin(ctx);
        unsafe {
            let layout = device
                .device
                .create_input_layout(&layout, &vs_code)
                .unwrap();
            let vs = device.device.create_vertex_shader(&vs_code).unwrap();
            let ps = device.device.create_pixel_shader(&ps_code).unwrap();
            ctx.ia_set_input_layout(layout);
            ctx.ia_set_vertex_buffer(vb, 28, 0);
            ctx.ia_set_index_buffer(ib, d3d11::format::R16_UINT, 0);
            ctx.ia_set_topology(d3d11::TOPOLOGY_TRIANGLES);
            ctx.vs_set_shader(vs);
            ctx.vs_set_constant_buffer(cb);
            ctx.ps_set_shader(ps);
            ctx.draw_indexed(3, 0, 0);
            let pixels = target.read(ctx);
            // BGRA readback: post-divide Z, UV.x, logical red, eye depth.
            let pixel = pixels[23 * WIDTH as usize + 23];
            assert!(
                pixel
                    .into_iter()
                    .zip([191, 64, 51, 128])
                    .all(|(value, expected)| value.abs_diff(expected) <= 1),
                "{pixel:?}"
            );
            for resource in [layout, vs, ps, vb, ib, cb] {
                resource.release();
            }
        }
        target.release();
        unsafe {
            ctx.release();
            device.device.release();
        }
    }

    #[test]
    fn differing_reciprocal_depth_matches_perspective_in_both_views() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, page_pixels) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.unwrap();
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).unwrap(),
            fog: Some(FOG),
        };

        for mirror in [false, true] {
            let (mut front, back) = two_triangles();
            // The first pass is an independent camera, not a rescaled viewport.
            for (i, row) in front.0.iter_mut().enumerate() {
                put(row, vertex::OFFSET_RHW, [0.25, 1.0, 3.0][i]);
                if mirror {
                    let x = f32::from_le_bytes(row[..4].try_into().unwrap());
                    put(row, vertex::OFFSET_X, WIDTH as f32 - 1.0 - x);
                }
            }
            // The test reflects X explicitly, so restore the submitted
            // winding for the same front-face rasterizer as the CPU oracle.
            if mirror {
                front.0.swap(1, 2);
            }
            let submissions = buckets(&[(1, Class::Cutout, &back), (2, Class::Blended, &front)]);
            target.begin(device.context);
            let draws = submissions
                .iter()
                .map(|bucket| Draw { page: view, bucket })
                .collect::<Vec<_>>();
            unsafe { pipeline.draw_all(&draws, &settings).unwrap() };
            let pixels = target.read(device.context);

            let expected = reference::render(
                WIDTH,
                HEIGHT,
                BACKGROUND,
                &[
                    (back.triangle(), Class::Cutout),
                    (front.triangle(), Class::Blended),
                ],
                &settings,
                &page_pixels,
            );
            let mut flat = front;
            for row in &mut flat.0 {
                put(row, vertex::OFFSET_RHW, 1.0);
            }
            let affine = reference::render(
                WIDTH,
                HEIGHT,
                BACKGROUND,
                &[
                    (back.triangle(), Class::Cutout),
                    (flat.triangle(), Class::Blended),
                ],
                &settings,
                &page_pixels,
            );
            let different =
                |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).any(|(&a, &b)| a.abs_diff(b) > 1);
            let mismatch = pixels
                .iter()
                .zip(&expected)
                .filter(|(a, b)| different(a, b))
                .count();
            let affine_mismatch = pixels
                .iter()
                .zip(&affine)
                .filter(|(a, b)| different(a, b))
                .count();
            assert!(mismatch <= 5, "mirror={mirror} mismatches={mismatch}");
            assert!(
                affine_mismatch > 60,
                "test must distinguish affine interpolation"
            );
        }
        unsafe {
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn indexed_group_matches_expanded_pixels_in_two_views() {
        use nfs5_custom_tracks_core::track_primitives::{Corner, IndexedGroup};

        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, _) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        let (first, second) = two_triangles();
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).unwrap(),
            fog: Some(FOG),
        };
        let group = IndexedGroup {
            corners: (0..5)
                .map(|i| Corner {
                    position: i * 16,
                    uv: i * 8,
                    diffuse: 0,
                })
                .collect(),
            // The first two triangles use opposite windings. Another
            // triangle shares positions but has a real UV/color seam.
            indices: vec![0, 1, 2, 0, 2, 1, 3, 4, 2],
            min: [0.; 3],
            max: [1.; 3],
        };

        for mirror in [false, true] {
            let mut rows = first.0.clone();
            rows.push(first.0[0].clone());
            rows.push(first.0[1].clone());
            put(&mut rows[3], vertex::OFFSET_U0, 0.8);
            rows[4][vertex::OFFSET_DIFFUSE as usize] = 0x11;
            if mirror {
                for v in &mut rows {
                    let x = f32::from_le_bytes(v[..4].try_into().unwrap());
                    put(v, vertex::OFFSET_X, WIDTH as f32 - 1.0 - x);
                }
            }

            // Independent, fully expanded baseline with explicit index order.
            let order = [0, 1, 2, 0, 2, 1, 3, 4, 2];
            let flat = Batch {
                vertices: order
                    .iter()
                    .flat_map(|&i| rows[i][..32].iter().copied())
                    .collect(),
                stride: 32,
                indices: (0..9).collect(),
            };
            let compact = crate::render::indexed_draw::project_group(&group, |c| {
                rows.get(c.position / 16)?.get(..32)?.try_into().ok()
            })
            .unwrap();
            assert!(compact.vertices.len() < flat.vertices.len());
            let clip = if mirror {
                [28, 4, 60, 44]
            } else {
                [0, 0, 60, 60]
            };
            for class in [Class::Cutout, Class::Blended] {
                let render = |batch: &Batch| {
                    let mut batcher = Batcher::new(96, 96);
                    let foreground = Key {
                        page: 1,
                        class: Class::Cutout,
                        clip,
                    };
                    let geometry = Key {
                        page: 2,
                        class,
                        clip,
                    };
                    let mut buckets = batcher.push(foreground, &second.batch()).ready;
                    buckets.extend(batcher.push(geometry, batch).ready);
                    buckets.extend(batcher.flush());
                    target.begin(device.context);
                    let draws: Vec<_> = buckets
                        .iter()
                        .map(|bucket| Draw { page: view, bucket })
                        .collect();
                    unsafe { pipeline.draw_all(&draws, &settings).unwrap() };
                    target.read(device.context)
                };
                let expected = render(&flat);
                assert!(
                    expected
                        .iter()
                        .filter(|&&p| p != reference::to_unorm(BACKGROUND))
                        .count()
                        > 100
                );
                assert_eq!(
                    render(&compact),
                    expected,
                    "mirror={mirror} class={class:?}"
                );
            }
        }

        unsafe {
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn a_draw_gives_every_binding_back() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, _) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        let (first, _) = two_triangles();
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).expect("target"),
            fog: None,
        };

        // A state of our own that the draw must not disturb: nothing bound in IA
        // or either shader stage, a distinguishing blend state, and this target.
        let foreign_blend = unsafe { device.device.create_blend_state(&blended()) }.expect("blend");
        // A depth state of its own, with no depth write and a different stencil
        // reference, so a leaked one is visible.
        let foreign_depth = unsafe {
            device
                .device
                .create_depth_stencil_state(&d3d11::DepthStencilDesc {
                    depth_write_mask: 0,
                    ..d3d11::DepthStencilDesc::default()
                })
        }
        .expect("depth state");
        target.begin(device.context);
        unsafe {
            device.context.ia_set_input_layout(Com::NULL);
            device.context.ia_set_vertex_buffer(Com::NULL, 0, 0);
            device
                .context
                .ia_set_index_buffer(Com::NULL, d3d11::format::R32_UINT, 0);
            device.context.vs_set_shader(Com::NULL);
            device.context.ps_set_shader(Com::NULL);
            device.context.vs_set_constant_buffer(Com::NULL);
            device.context.ps_set_constant_buffer(Com::NULL);
            device.context.ps_set_shader_resource(Com::NULL);
            device.context.ps_set_sampler(Com::NULL);
            device.context.om_set_blend_state(foreign_blend);
            device
                .context
                .om_set_depth_stencil_state_with(foreign_depth, 3);
        }

        let bucket = buckets(&[(1, Class::Blended, &first)]).remove(0);
        unsafe {
            pipeline
                .draw_all(
                    &[Draw {
                        page: view,
                        bucket: &bucket,
                    }],
                    &settings,
                )
                .expect("the draw succeeds");
        }

        unsafe {
            assert!(
                device.context.ia_get_input_layout().is_null(),
                "the input layout leaked"
            );
            assert!(
                device.context.ia_get_vertex_buffer().0.is_null(),
                "the vertex buffer leaked"
            );
            assert!(
                device.context.ia_get_index_buffer().0.is_null(),
                "the index buffer leaked"
            );
            assert!(
                device.context.vs_get_shader().is_null(),
                "the vertex shader leaked"
            );
            assert!(
                device.context.ps_get_shader().is_null(),
                "the pixel shader leaked"
            );
            assert!(
                device.context.vs_get_constant_buffer().is_null(),
                "the vertex constants leaked"
            );
            assert!(
                device.context.ps_get_constant_buffer().is_null(),
                "the pixel constants leaked"
            );
            assert!(
                device.context.ps_get_shader_resource().is_null(),
                "the shader resource leaked"
            );
            assert!(
                device.context.ps_get_sampler().is_null(),
                "the sampler leaked"
            );
            let (blend, _, _) = device.context.om_get_blend_state();
            assert_eq!(blend, foreign_blend, "the blend state was not restored");
            blend.release();

            // The class decides the depth state per bucket, so leaving ours in
            // place would change how the driver's own geometry writes depth for
            // the rest of the frame.
            let (depth_state, stencil_reference) = device.context.om_get_depth_stencil_state();
            assert_eq!(
                depth_state, foreign_depth,
                "the depth-stencil state was not restored"
            );
            assert_eq!(
                stencil_reference, 3,
                "the stencil reference was not restored"
            );
            depth_state.release();

            let (colour, depth) = device.context.om_get_render_targets();
            assert_eq!(colour, target.colour_view, "the render target was changed");
            assert_eq!(depth, target.depth_view, "the depth target was changed");
            colour.release();
            depth.release();
        }

        unsafe {
            foreign_blend.release();
            foreign_depth.release();
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn the_cutout_discards_below_its_reference() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, _) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        // Diffuse alpha 0x40 (0.25) with a 0.5 cut-out: nothing may be drawn.
        let scene = Scene(vec![
            vertex(8.0, 8.0, 0.5, [0.0, 0.0], 0x40_FF_FF_FF, 255),
            vertex(56.3, 12.7, 0.5, [1.0, 0.0], 0x40_FF_FF_FF, 255),
            vertex(20.9, 56.1, 0.5, [0.0, 1.0], 0x40_FF_FF_FF, 255),
        ]);
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).expect("target"),
            fog: None,
        };
        let bucket = buckets(&[(1, Class::Cutout, &scene)]).remove(0);
        target.begin(device.context);
        unsafe {
            pipeline
                .draw_all(
                    &[Draw {
                        page: view,
                        bucket: &bucket,
                    }],
                    &settings,
                )
                .expect("the draw succeeds");
        }
        let rendered = target.read(device.context);
        let background = reference::to_unorm(BACKGROUND);
        assert!(
            rendered.iter().all(|pixel| *pixel == background),
            "a cut-out triangle must leave the background untouched"
        );

        unsafe {
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn a_multi_bucket_frame_draws_in_fewer_calls_and_matches_the_cpu_reference() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, page_pixels) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).expect("target"),
            fog: Some(FOG),
        };

        // A frame of forty submissions over three keys: an opaque cut-out page
        // covering the whole frame, a blended page over part of it, and a second
        // blended page interleaved so the order matters.
        // Fractional coordinates throughout: a vertex on an exact pixel centre sits
        // on the fill rule.s boundary, where the device and the reference may
        // legitimately disagree about one row of pixels.
        let opaque = Scene(vec![
            vertex(-4.37, -4.71, 0.9, [0.0, 0.0], 0xFF_FF_FF_FF, 255),
            vertex(70.63, -4.19, 0.9, [1.0, 0.0], 0xFF_FF_FF_FF, 255),
            vertex(-4.91, 70.13, 0.9, [0.0, 1.0], 0xFF_FF_FF_FF, 255),
        ]);
        let blended_a = Scene(vec![
            vertex(6.37, 6.71, 0.5, [0.1, 0.1], 0x80_F0_80_40, 120),
            vertex(40.63, 10.19, 0.5, [0.9, 0.1], 0x80_F0_80_40, 120),
            vertex(14.91, 40.13, 0.5, [0.1, 0.9], 0x80_F0_80_40, 120),
        ]);
        let blended_b = Scene(vec![
            vertex(24.37, 20.71, 0.3, [0.4, 0.4], 0x60_40_80_F0, 200),
            vertex(58.63, 24.19, 0.3, [0.8, 0.4], 0x60_40_80_F0, 200),
            vertex(30.91, 58.13, 0.3, [0.4, 0.8], 0x60_40_80_F0, 200),
        ]);

        let mut submissions: Vec<(u32, Class, &Scene)> = Vec::new();
        // The cut-out page is re-submitted throughout the frame; being order-free
        // it must collapse into one bucket, not one per run.
        for _ in 0..20 {
            submissions.push((1, Class::Cutout, &opaque));
        }
        for _ in 0..10 {
            submissions.push((2, Class::Blended, &blended_a));
        }
        for _ in 0..10 {
            submissions.push((3, Class::Blended, &blended_b));
        }
        let buckets = buckets(&submissions);
        assert!(
            buckets.len() < submissions.len() / 4,
            "{} submissions became {} draws, which is not a reduction",
            submissions.len(),
            buckets.len()
        );

        target.begin(device.context);
        let draws: Vec<Draw<'_>> = buckets
            .iter()
            .map(|bucket| Draw { page: view, bucket })
            .collect();
        unsafe {
            pipeline
                .draw_all(&draws, &settings)
                .expect("the draws succeed");
        }
        let rendered = target.read(device.context);

        // The CPU reference walks the buckets in the order the pipeline draws them:
        // cut-out first, then blended in submission order. The cut-out bucket holds
        // twenty copies of one opaque triangle, which is the same picture as one;
        // the blended buckets accumulate a layer per triangle, so every copy is
        // replayed.
        let mut ordered: Vec<(Triangle, Class)> = vec![(opaque.triangle(), Class::Cutout)];
        for bucket in &buckets {
            if bucket.key().class == Class::Cutout {
                continue;
            }
            let triangle = match bucket.key().page {
                2 => blended_a.triangle(),
                _ => blended_b.triangle(),
            };
            for _ in 0..bucket.triangles() {
                ordered.push((triangle, Class::Blended));
            }
        }
        let expected =
            reference::render(WIDTH, HEIGHT, BACKGROUND, &ordered, &settings, &page_pixels);

        // Every interior pixel must match. Pixels whose centre lies exactly on a
        // triangle edge are excluded, because that is where the device's top-left
        // fill rule and this reference may legitimately choose differently.
        let edges = reference::boundary_mask(WIDTH, HEIGHT, &ordered, &settings);
        let mut differing = 0_usize;
        let mut compared = 0_usize;
        for (index, (actual, wanted)) in rendered.iter().zip(&expected).enumerate() {
            if edges[index] {
                continue;
            }
            compared += 1;
            if let Some(channel) = actual
                .iter()
                .zip(wanted)
                .position(|(a, w)| a.abs_diff(*w) > 1)
            {
                if differing < 8 {
                    eprintln!(
                        "pixel ({}, {}): channel {channel} is {:?}, not {:?}",
                        index as u32 % WIDTH,
                        index as u32 / WIDTH,
                        actual,
                        wanted
                    );
                }
                differing += 1;
            }
        }
        assert!(
            compared > (WIDTH * HEIGHT / 2) as usize,
            "only {compared} of {} pixels were compared",
            WIDTH * HEIGHT
        );
        assert_eq!(
            differing,
            0,
            "the batched frame differs from the CPU reference in {differing} pixel(s) over {} \
             draws",
            buckets.len()
        );

        unsafe {
            pipeline.release();
            view.release();
        }
        target.release();
        unsafe {
            device.context.release();
            device.device.release();
        }
    }

    #[test]
    fn the_batch_limits_are_the_engine_staging_span() {
        // `MAX_VERTICES` is the staging span divided by the 40-byte vertex. A full
        // strip of that many vertices is the largest index list the engine can
        // hand over, and it has to fit the index buffer.
        assert_eq!(calls::MAX_VERTICES, 1612);
        let bytes = vec![0_u8; calls::MAX_VERTICES * 40];
        let strip = calls::Batch::from_submission(
            Topology::Strip,
            calls::MAX_VERTICES as i32 - 2,
            &bytes,
            40,
            None,
        )
        .expect("the largest strip expands");
        assert!(
            strip.indices.len() <= INDEX_CAPACITY as usize,
            "{} indices exceed the {} the buffer holds",
            strip.indices.len(),
            INDEX_CAPACITY
        );
        // The buffer holds 16-bit indices: the staging bound is what makes that
        // safe, so the two numbers are asserted together.
        assert!(calls::MAX_VERTICES <= usize::from(u16::MAX));
        assert!(
            strip
                .indices
                .iter()
                .all(|index| *index <= u32::from(u16::MAX)),
            "an index of the largest strip does not fit the 16-bit index buffer"
        );
        let single = calls::Batch::from_submission(Topology::Mesh, 1, &bytes[..120], 40, None)
            .expect("one triangle");
        assert_eq!(single.stride, 40);
        assert_eq!(single.indices.len(), 3);
    }

    #[test]
    fn a_null_com_is_not_called() {
        // Every getter tolerates a null interface, which is what the save path
        // sees when the driver has nothing bound.
        let null = Com::NULL;
        assert!(null.is_null());
        unsafe { null.release() };
    }
}
