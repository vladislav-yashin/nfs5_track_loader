//! The two shaders the accelerated path draws with.
//!
//! The engine submits vertices that are already transformed, lit, fogged and
//! clipped, so there is no matrix to apply: the vertex shader only moves the
//! screen-space position to clip space, exactly as the plug-in's own scene
//! shader does, and carries the diffuse colour, the first texture-coordinate set
//! and the fog factor to the pixel shader.
//!
//! The pixel shader is the smallest form of the plug-in's material path: sample
//! the page, modulate by the diffuse colour, discard cut-out texels, and mix
//! towards the fog colour by the factor the engine carried in `specular.a`.
//! D3D11 has no alpha test, so the cut-out is `clip()`, the same technique the
//! plug-in uses.
//!
//! There is no shader compiler on the build machine (no `fxc`, no Windows SDK),
//! so the bytecode is produced at run time from the system `d3dcompiler_47.dll`
//! rather than embedded. That decision is recorded in the change's design.
//!
//! The shaders are authored against the engine's interfaces and the observed
//! vertex layout; nothing here is taken from the plug-in's source.

/// Semantic names, which must match the input layout.
pub const SEMANTIC_POSITION: &[u8] = b"POSITION\0";
pub const SEMANTIC_DIFFUSE: &[u8] = b"COLOR\0";
pub const SEMANTIC_SPECULAR: &[u8] = b"COLOR\0";
pub const SEMANTIC_UV0: &[u8] = b"TEXCOORD\0";

/// Entry point names.
pub const VERTEX_ENTRY: &[u8] = b"MainVS\0";
pub const PIXEL_ENTRY: &[u8] = b"MainPS\0";

/// Shader models: the smallest the captured device can guarantee.
pub const VERTEX_TARGET: &[u8] = b"vs_4_0\0";
pub const PIXEL_TARGET: &[u8] = b"ps_4_0\0";

/// `D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_IEEE_STRICTNESS`.
///
/// Level 3 is the only optimization level that may share the flag word with
/// strictness: 0x4000 would select level 0 and contradict it. Strictness is on
/// so the shader's arithmetic is reproducible against the CPU reference the
/// headless test compares with.
pub const COMPILE_FLAGS: u32 = 0x8000 | 0x2000;

/// Constant buffer shared by both stages.
///
/// `g_Target` is `(width, height, 1 / width, 1 / height)` of the logical frame,
/// `g_FogColor.w` enables the fog mix, and `g_Cutout.w` enables the cut-out with
/// `g_Cutout.x` as its reference.
pub const VERTEX_SOURCE: &str = r"
cbuffer DrawConstants : register( b0 )
{
    float4 g_Target;
    float4 g_FogColor;
    float4 g_Cutout;
};

struct VertexIn
{
    float4 m_Position : POSITION;
    float4 m_Diffuse  : COLOR0;
    float4 m_Specular : COLOR1;
    float2 m_Uv0      : TEXCOORD0;
};

struct PixelIn
{
    float4 m_Position : SV_Position;
    float4 m_Diffuse  : COLOR0;
    float2 m_Uv0      : TEXCOORD0;
    float  m_Fog      : TEXCOORD1;
};

PixelIn MainVS( VertexIn input )
{
    PixelIn output;

    // D3D7 pixel centres sit on integers, D3D11 ones on halves.
    float2 ndc;
    ndc.x = ( input.m_Position.x + 0.5 ) * g_Target.z * 2.0 - 1.0;
    ndc.y = 1.0 - ( input.m_Position.y + 0.5 ) * g_Target.w * 2.0;

    // Preserve perspective interpolation for UV, colour and fog. Scaling
    // all clip coordinates leaves the screen position and depth unchanged.
    float rhw = input.m_Position.w;
    float w = (rhw > 0.0 && rhw < 1e30) ? 1.0 / rhw : 1.0;
    output.m_Position = float4( ndc * w, saturate( input.m_Position.z ) * w, w );
    // The vertex stream is B8G8R8A8_UNORM, so the colour needs no swizzle here.
    output.m_Diffuse = input.m_Diffuse;
    output.m_Uv0 = input.m_Uv0;
    // The engine stores the fog factor in the top byte of the specular colour.
    output.m_Fog = input.m_Specular.w;
    return output;
}
";

/// The pixel shader.
pub const PIXEL_SOURCE: &str = r"
cbuffer DrawConstants : register( b0 )
{
    float4 g_Target;
    float4 g_FogColor;
    float4 g_Cutout;
};

Texture2D g_Page : register( t0 );
SamplerState g_PageSampler : register( s0 );

struct PixelIn
{
    float4 m_Position : SV_Position;
    float4 m_Diffuse  : COLOR0;
    float2 m_Uv0      : TEXCOORD0;
    float  m_Fog      : TEXCOORD1;
};

float4 MainPS( PixelIn input ) : SV_Target
{
    float4 page = g_Page.Sample( g_PageSampler, input.m_Uv0 );
    float4 colour = saturate( page * input.m_Diffuse );

    // D3D11 has no alpha test; discard instead.
    if ( g_Cutout.w != 0.0 )
        clip( colour.a - g_Cutout.x );

    if ( g_FogColor.w != 0.0 )
        colour.rgb = lerp( g_FogColor.rgb, colour.rgb, saturate( input.m_Fog ) );

    return colour;
}
";

#[cfg(windows)]
mod runtime {
    use core::ffi::c_void;

    const D3DCOMPILER: &[u8] = b"d3dcompiler_47.dll\0";
    const D3DCOMPILE: &[u8] = b"D3DCompile\0";

    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    /// `ID3DBlob`, of which only the buffer is used.
    #[derive(Clone, Copy)]
    struct Blob(*mut c_void);

    impl Blob {
        const NULL: Self = Self(core::ptr::null_mut());

        #[must_use]
        fn is_null(self) -> bool {
            self.0.is_null()
        }

        unsafe fn bytes(self) -> &'static [u8] {
            let vtable = unsafe { *(self.0 as *const *const usize) };
            let buffer: unsafe extern "system" fn(*mut c_void) -> *const c_void =
                unsafe { core::mem::transmute_copy(&*vtable.add(3)) };
            let size: unsafe extern "system" fn(*mut c_void) -> usize =
                unsafe { core::mem::transmute_copy(&*vtable.add(4)) };
            let data = unsafe { buffer(self.0) }.cast::<u8>();
            let length = unsafe { size(self.0) };
            if data.is_null() || length == 0 {
                return &[];
            }
            unsafe { core::slice::from_raw_parts(data, length) }
        }

        unsafe fn release(self) {
            if self.is_null() {
                return;
            }
            let vtable = unsafe { *(self.0 as *const *const usize) };
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                unsafe { core::mem::transmute_copy(&*vtable.add(2)) };
            unsafe { release(self.0) };
        }
    }

    type CompileFn = unsafe extern "system" fn(
        *const u8,
        usize,
        *const u8,
        *const c_void,
        *mut c_void,
        *const u8,
        *const u8,
        u32,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> i32;

    /// The compiler module, kept for the process lifetime.
    static COMPILER: std::sync::atomic::AtomicPtr<c_void> =
        std::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

    unsafe fn compiler() -> Option<*mut c_void> {
        use std::sync::atomic::Ordering;
        let loaded = COMPILER.load(Ordering::SeqCst);
        if !loaded.is_null() {
            return Some(loaded);
        }
        let module = unsafe { LoadLibraryA(D3DCOMPILER.as_ptr()) };
        if module.is_null() {
            return None;
        }
        COMPILER.store(module, Ordering::SeqCst);
        Some(module)
    }

    /// Compiles one entry point.
    fn compile(
        source: &str,
        entry: &[u8],
        target: &[u8],
        flags: u32,
    ) -> std::result::Result<Vec<u8>, String> {
        let module = unsafe { compiler() }.ok_or("d3dcompiler_47.dll could not be loaded")?;
        let address = unsafe { GetProcAddress(module, D3DCOMPILE.as_ptr()) };
        if address.is_null() {
            return Err("d3dcompiler_47.dll has no D3DCompile entry".into());
        }
        let compile: CompileFn = unsafe { core::mem::transmute(address) };

        let name = b"nfs5_custom_tracks\0";
        let mut code = Blob::NULL;
        let mut errors = Blob::NULL;
        let result = unsafe {
            compile(
                source.as_ptr(),
                source.len(),
                name.as_ptr(),
                core::ptr::null(),
                core::ptr::null_mut(),
                entry.as_ptr(),
                target.as_ptr(),
                flags,
                0,
                &mut code.0,
                &mut errors.0,
            )
        };
        if result != 0 || code.is_null() {
            let message = unsafe { errors.bytes() };
            let text = String::from_utf8_lossy(message).trim().to_owned();
            unsafe {
                errors.release();
                code.release();
            }
            return Err(format!(
                "shader compilation failed ({result:#010X}): {text}"
            ));
        }
        let bytecode = unsafe { code.bytes() }.to_vec();
        unsafe {
            code.release();
            errors.release();
        }
        Ok(bytecode)
    }

    /// Compiles the vertex shader.
    pub fn vertex() -> std::result::Result<Vec<u8>, String> {
        compile(
            super::VERTEX_SOURCE,
            super::VERTEX_ENTRY,
            super::VERTEX_TARGET,
            super::COMPILE_FLAGS,
        )
    }

    #[cfg(test)]
    pub(crate) fn static_vertex() -> std::result::Result<Vec<u8>, String> {
        compile(
            super::STATIC_VERTEX_SOURCE,
            super::VERTEX_ENTRY,
            super::VERTEX_TARGET,
            super::COMPILE_FLAGS,
        )
    }

    #[cfg(target_arch = "x86")]
    pub(crate) fn stock_vertex() -> Result<Vec<u8>, String> {
        compile(
            super::STATIC_VERTEX_SOURCE,
            b"MainStockVS\x00",
            super::VERTEX_TARGET,
            super::COMPILE_FLAGS,
        )
    }

    #[cfg(test)]
    pub(crate) fn stock_bridge() -> std::result::Result<(Vec<u8>, Vec<u8>), String> {
        let vs = compile(
            super::STATIC_VERTEX_SOURCE,
            b"MainStockVS\x00",
            super::VERTEX_TARGET,
            super::COMPILE_FLAGS,
        )?;
        let ps = compile(
            super::STATIC_VERTEX_SOURCE,
            b"ProbeStockPS\x00",
            super::PIXEL_TARGET,
            super::COMPILE_FLAGS,
        )?;
        Ok((vs, ps))
    }

    #[cfg(all(test, target_arch = "x86"))]
    pub(crate) fn stock_reference(file: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
        // Use the fixture's shader as a black-box oracle. The source stays
        // in the local reference binary and is not part of this project.
        const START: &[u8] = b"cbuffer DrawConstants : register( b0 )";
        let start = file
            .windows(START.len())
            .position(|v| v == START)
            .ok_or("missing stock scene shader")?;
        let source = &file[start..];
        let end = source
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated shader")?;
        let source = std::str::from_utf8(&source[..end]).map_err(|e| e.to_string())?;
        Ok((
            compile(
                source,
                super::VERTEX_ENTRY,
                super::VERTEX_TARGET,
                super::COMPILE_FLAGS,
            )?,
            compile(
                source,
                super::PIXEL_ENTRY,
                super::PIXEL_TARGET,
                super::COMPILE_FLAGS,
            )?,
        ))
    }

    /// Compiles the pixel shader.
    pub fn pixel() -> std::result::Result<Vec<u8>, String> {
        compile(
            super::PIXEL_SOURCE,
            super::PIXEL_ENTRY,
            super::PIXEL_TARGET,
            super::COMPILE_FLAGS,
        )
    }
}

#[cfg(all(test, windows, target_arch = "x86"))]
pub(crate) use runtime::stock_reference;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) use runtime::stock_vertex;
#[cfg(all(test, windows))]
pub(crate) use runtime::{static_vertex, stock_bridge};

#[cfg(any(test, all(windows, target_arch = "x86")))]
const STATIC_VERTEX_SOURCE: &str = r"
cbuffer ViewTransform : register(b0) { float4 world_to_clip[4]; };
struct Input {
    float4 position : POSITION;
    float4 diffuse : COLOR0;
    float2 uv : TEXCOORD0;
};
struct Output {
    float4 position : SV_Position;
    float4 diffuse : COLOR0;
    float2 uv : TEXCOORD0;
    float fog : TEXCOORD1;
};
Output MainVS(Input v) {
    Output o;
    o.position = float4(
        dot(world_to_clip[0], v.position), dot(world_to_clip[1], v.position),
        dot(world_to_clip[2], v.position), dot(world_to_clip[3], v.position));
    o.diffuse = v.diffuse;
    o.uv = v.uv;
    o.fog = 1.0;
    return o;
}

// ABI of the observed stock DX11 material stage. This independent bridge
// is only for the zero-specular, single-UV, positive-W test subset.
struct StockVaryings {
    float4 position : SV_Position;
    float4 diffuse : COLOR0;
    float4 secondary : COLOR1;
    float4 uvs : TEXCOORD0;
    float z : TEXCOORD1;
    float eye_z : TEXCOORD2;
};
StockVaryings MainStockVS(Input v) {
    Output projected = MainVS(v);
    StockVaryings o;
    o.position = projected.position;
    o.diffuse = v.diffuse;
    o.secondary = 0;
    o.uvs = float4(v.uv, 0, 0);
    o.z = o.position.z / o.position.w;
    o.eye_z = o.position.w;
    return o;
}
// Synthetic ABI consumer, not a reimplementation of the game's material.
float4 ProbeStockPS(StockVaryings i) : SV_Target {
    return float4(i.diffuse.r, i.uvs.x + i.uvs.w, i.z,
                  0.0625 * i.eye_z + i.secondary.a);
}
";

#[cfg(windows)]
pub use runtime::{pixel, vertex};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sources_declare_the_constants_the_pipeline_fills() {
        for source in [VERTEX_SOURCE, PIXEL_SOURCE] {
            for field in ["g_Target", "g_FogColor", "g_Cutout"] {
                assert!(source.contains(field), "cbuffer misses {field}");
            }
        }
    }

    #[test]
    fn the_vertex_shader_maps_screen_space_to_clip_space() {
        // Same two lines the plug-in's scene shader uses.
        assert!(VERTEX_SOURCE.contains("( input.m_Position.x + 0.5 ) * g_Target.z * 2.0 - 1.0"));
        assert!(VERTEX_SOURCE.contains("1.0 - ( input.m_Position.y + 0.5 ) * g_Target.w * 2.0"));
        assert!(VERTEX_SOURCE.contains("saturate( input.m_Position.z )"));
    }

    #[test]
    fn the_pixel_shader_modulates_discards_and_fogs() {
        assert!(PIXEL_SOURCE.contains("page * input.m_Diffuse"));
        assert!(PIXEL_SOURCE.contains("clip( colour.a - g_Cutout.x )"));
        assert!(PIXEL_SOURCE.contains("lerp( g_FogColor.rgb"));
    }

    #[test]
    fn the_semantic_names_are_null_terminated() {
        for name in [
            SEMANTIC_POSITION,
            SEMANTIC_DIFFUSE,
            SEMANTIC_SPECULAR,
            SEMANTIC_UV0,
            VERTEX_ENTRY,
            PIXEL_ENTRY,
            VERTEX_TARGET,
            PIXEL_TARGET,
        ] {
            assert_eq!(name.last(), Some(&0), "{name:?} must be a C string");
        }
    }

    /// The compiler is part of the system, not of the build, so this is also the
    /// check that the accelerated path has a shader source on a plain machine.
    #[cfg(windows)]
    #[test]
    fn the_system_compiler_produces_bytecode_for_both_stages() {
        let vertex = vertex().expect("the vertex shader compiles");
        let pixel = pixel().expect("the pixel shader compiles");
        assert!(vertex.len() > 64, "vertex bytecode is {} B", vertex.len());
        assert!(pixel.len() > 64, "pixel bytecode is {} B", pixel.len());
        // A DXBC container, not a text blob.
        assert_eq!(&vertex[..4], b"DXBC");
        assert_eq!(&pixel[..4], b"DXBC");
    }
}
