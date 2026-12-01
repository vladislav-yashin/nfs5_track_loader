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

use crate::render::calls::Batch;
use crate::render::d3d11::{self, Com};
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

/// Largest vertex buffer the accelerated path allocates, in vertices.
const VERTEX_CAPACITY: u32 = crate::render::calls::MAX_VERTICES as u32;
/// Largest index buffer, in indices: a full strip of 1610 triangles.
const INDEX_CAPACITY: u32 = VERTEX_CAPACITY * 3;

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
    blend: Com,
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
        })
    }

    /// Draws one batch with the captured page bound.
    ///
    /// The whole pipeline state this function touches is restored before it
    /// returns, whether the draw succeeded or not.
    ///
    /// # Safety
    ///
    /// Must be called from the thread that owns the device context, with the
    /// driver's render targets and viewport current.
    pub unsafe fn draw(&self, batch: &Batch, settings: &Settings, page: Com) -> Result<(), String> {
        if batch.indices.is_empty() || batch.vertices.is_empty() {
            return Ok(());
        }
        let count = batch.vertices.len() / batch.stride as usize;
        if count > VERTEX_CAPACITY as usize || batch.indices.len() > INDEX_CAPACITY as usize {
            return Err(format!(
                "batch of {count} vertices and {} indices exceeds the buffers",
                batch.indices.len()
            ));
        }
        // The buffer holds 16-bit indices, which the 1612-vertex staging bound
        // always fits; anything larger would be a staging bug, so refuse it
        // rather than truncate it into a corrupt triangle.
        if let Some(index) = batch
            .indices
            .iter()
            .find(|index| **index > u32::from(u16::MAX))
        {
            return Err(format!(
                "index {index} of {} does not fit the 16-bit index buffer",
                batch.indices.len()
            ));
        }

        unsafe {
            self.upload(batch)?;
            self.upload_constants(settings);
        }

        let saved = unsafe { State::capture(self.context) };

        unsafe {
            self.context.ia_set_input_layout(self.layout);
            self.context
                .ia_set_vertex_buffer(self.vertex_buffer, batch.stride, 0);
            self.context
                .ia_set_index_buffer(self.index_buffer, d3d11::format::R16_UINT, 0);
            self.context.ia_set_topology(d3d11::TOPOLOGY_TRIANGLES);
            self.context.vs_set_shader(self.vertex_shader);
            self.context.ps_set_shader(self.pixel_shader);
            self.context.vs_set_constant_buffer(self.constants);
            self.context.ps_set_constant_buffer(self.constants);
            self.context.ps_set_shader_resource(page);
            self.context.ps_set_sampler(self.sampler);
            self.context.om_set_blend_state(self.blend);
            self.context.draw_indexed(batch.indices.len() as u32, 0, 0);
        }

        unsafe { saved.restore(self.context) };
        Ok(())
    }

    unsafe fn upload(&self, batch: &Batch) -> Result<(), String> {
        let mapped = unsafe {
            self.context
                .map(self.vertex_buffer, 0, d3d11::MAP_WRITE_DISCARD)
        }
        .ok_or("the vertex buffer could not be mapped")?;
        unsafe {
            core::ptr::copy_nonoverlapping(
                batch.vertices.as_ptr(),
                mapped.data,
                batch.vertices.len(),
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
            for (offset, index) in batch.indices.iter().enumerate() {
                destination.add(offset).write(*index as u16);
            }
        };
        unsafe { self.context.unmap(self.index_buffer, 0) };
        Ok(())
    }

    fn upload_constants(&self, settings: &Settings) {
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
                settings.cutout.unwrap_or(0.0),
                0.0,
                0.0,
                if settings.cutout.is_some() { 1.0 } else { 0.0 },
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
    /// The pipeline must not be used afterwards, and the loader never releases it:
    /// it lives for the process lifetime. Only the headless test gives it back.
    #[cfg(test)]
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
}

impl State {
    /// Reads the bindings our draw overwrites. Each object comes back with a
    /// reference that `restore` gives up again.
    unsafe fn capture(context: Com) -> Self {
        let (vertex_buffer, vertex_stride, vertex_offset) =
            unsafe { context.ia_get_vertex_buffer() };
        let (index_buffer, index_format, index_offset) = unsafe { context.ia_get_index_buffer() };
        let (blend, blend_factor, blend_mask) = unsafe { context.om_get_blend_state() };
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
        ] {
            unsafe { object.release() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::calls::{self, Topology};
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
            cutout: None,
        };

        target.begin(device.context);
        // Two submissions, so the second blends over the first.
        for scene in [&first, &second] {
            unsafe {
                pipeline
                    .draw(&scene.batch(), &settings, view)
                    .expect("the draw succeeds");
            }
        }
        let rendered = target.read(device.context);

        let expected = reference::render(
            WIDTH,
            HEIGHT,
            BACKGROUND,
            &[first.triangle(), second.triangle()],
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
    fn a_draw_gives_every_binding_back() {
        let device = Device::warp();
        let target = Frame::new(&device);
        let (view, _) = page(&device);
        let pipeline = unsafe { Pipeline::new(device.device, device.context) }.expect("pipeline");
        let (first, _) = two_triangles();
        let settings = Settings {
            target: Target::new(WIDTH, HEIGHT).expect("target"),
            fog: None,
            cutout: None,
        };

        // A state of our own that the draw must not disturb: nothing bound in IA
        // or either shader stage, a distinguishing blend state, and this target.
        let foreign_blend = unsafe { device.device.create_blend_state(&blended()) }.expect("blend");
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
        }

        unsafe {
            pipeline
                .draw(&first.batch(), &settings, view)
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

            let (colour, depth) = device.context.om_get_render_targets();
            assert_eq!(colour, target.colour_view, "the render target was changed");
            assert_eq!(depth, target.depth_view, "the depth target was changed");
            colour.release();
            depth.release();
        }

        unsafe {
            foreign_blend.release();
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
            cutout: Some(0.5),
        };
        target.begin(device.context);
        unsafe { pipeline.draw(&scene.batch(), &settings, view) }.expect("the draw succeeds");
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
